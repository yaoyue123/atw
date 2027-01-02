//! 数据源抽象与按能力分链（SOLID：新增数据源只需实现 `MarketDataProvider`）。
//!
//! 全部为真实公开行情接口，不包含任何合成/演示数据：
//! - 实时行情：腾讯 qt.gtimg.cn（含五档盘口）→ 东方财富 push2 ulist → 新浪 hq.sinajs.cn
//! - K 线/分时/资金流：东方财富 push2his（完整成交额/换手）→ 腾讯 newfqkline
//! - 全市场快照/板块/涨停池/龙虎榜/F10/新闻/公告/研报：东方财富公开接口
//! 每个能力单独组成降级链并带熔断与健康状态记录。

pub mod cache;
pub mod eastmoney;
pub mod http;
pub mod service;
pub mod sina;
pub mod tencent;

use crate::domain::*;
use std::collections::HashMap;
use std::sync::Mutex;

/// 统一数据源接口。未实现的能力默认返回错误，由能力链继续尝试其他源。
pub trait MarketDataProvider: Send + Sync {
    fn name(&self) -> &'static str;

    fn quotes(&self, _symbols: &[String]) -> Result<Vec<Quote>, String> {
        Err(format!("{} 不支持实时行情", self.name()))
    }
    fn indices(&self) -> Result<Vec<Quote>, String> {
        Err(format!("{} 不支持指数", self.name()))
    }
    fn kline(&self, _symbol: &str, _period: Period, _limit: usize) -> Result<Vec<Bar>, String> {
        Err(format!("{} 不支持K线", self.name()))
    }
    /// 指数 K 线（代码与个股可能重名，如 000001 上证指数/平安银行，因此单独成能力）。
    fn index_kline(&self, _symbol: &str, _period: Period, _limit: usize) -> Result<Vec<Bar>, String> {
        Err(format!("{} 不支持指数K线", self.name()))
    }
    fn intraday(&self, _symbol: &str) -> Result<Intraday, String> {
        Err(format!("{} 不支持分时", self.name()))
    }
    /// 全市场 A 股快照（含行业/概念/估值/成交额）。
    fn universe(&self) -> Result<Vec<StockSnapshot>, String> {
        Err(format!("{} 不支持全市场快照", self.name()))
    }
    fn market_snapshot(&self) -> Result<Vec<StockSnapshot>, String> {
        self.universe()
    }
    fn limit_pools(&self) -> Result<LimitPools, String> {
        Err(format!("{} 不支持涨停池", self.name()))
    }
    fn limit_up_pool(&self) -> Result<Vec<LimitUpStock>, String> {
        self.limit_pools().map(|p| p.limit_up)
    }
    fn boards(&self) -> Result<Vec<BoardInfo>, String> {
        Err(format!("{} 不支持板块", self.name()))
    }
    fn themes(&self) -> Result<Vec<ThemeInfo>, String> {
        self.boards().map(|b| {
            b.into_iter()
                .map(|x| ThemeInfo {
                    name: x.name,
                    change_pct: x.change_pct,
                    heat: x.heat,
                    up_count: x.up_count,
                    leader: x.leader,
                    stage: x.stage,
                    reason: format!("{} 板块涨跌 {:+.2}%，主力净流入 {} 亿", x.kind, x.change_pct, x.main_net / 1e8),
                })
                .collect()
        })
    }
    fn money_flow(&self, _symbol: &str) -> Result<MoneyFlow, String> {
        Err(format!("{} 不支持资金流", self.name()))
    }
    fn lhb(&self, _date: Option<&str>) -> Result<Vec<LhbItem>, String> {
        Err(format!("{} 不支持龙虎榜", self.name()))
    }
    fn lhb_seats(&self, _symbol: &str, _date: &str) -> Result<Vec<LhbSeat>, String> {
        Err(format!("{} 不支持龙虎榜席位", self.name()))
    }
    fn fast_news(&self) -> Result<Vec<NewsItem>, String> {
        Err(format!("{} 不支持快讯", self.name()))
    }
    fn stock_news(&self, _symbol: &str) -> Result<Vec<NewsItem>, String> {
        Err(format!("{} 不支持个股新闻", self.name()))
    }
    fn announcements(&self, _symbol: Option<&str>) -> Result<Vec<NewsItem>, String> {
        Err(format!("{} 不支持公告", self.name()))
    }
    fn reports(&self, _symbol: Option<&str>, _kind: &str) -> Result<Vec<ResearchReportItem>, String> {
        Err(format!("{} 不支持研报", self.name()))
    }
    fn news(&self, symbol: Option<&str>) -> Result<Vec<NewsItem>, String> {
        // 兼容旧接口：无代码取 7x24 快讯；有代码时合并个股新闻与公告。
        match symbol {
            None => self.fast_news(),
            Some(sym) => {
                let mut out = Vec::new();
                match self.stock_news(sym) {
                    Ok(v) => {
                        out.extend(v);
                        if let Ok(a) = self.announcements(Some(sym)) {
                            out.extend(a);
                        }
                    }
                    Err(e) => match self.announcements(Some(sym)) {
                        Ok(a) => out.extend(a),
                        Err(_) => return Err(e),
                    },
                }
                if out.is_empty() {
                    Err(format!("{} 无个股新闻/公告", self.name()))
                } else {
                    Ok(out)
                }
            }
        }
    }
    fn f10(&self, _symbol: &str) -> Result<F10Snapshot, String> {
        Err(format!("{} 不支持 F10", self.name()))
    }
    fn search_stocks(&self, _query: &str) -> Result<Vec<StockSnapshot>, String> {
        Err(format!("{} 不支持股票搜索", self.name()))
    }
    fn trade_date(&self) -> Result<String, String> {
        Err(format!("{} 不支持交易日历", self.name()))
    }
    fn ticks(&self, _symbol: &str, _limit: usize) -> Result<TickList, String> {
        Err(format!("{} 不支持逐笔成交", self.name()))
    }
    fn auction(&self, _symbol: &str) -> Result<AuctionData, String> {
        Err(format!("{} 不支持集合竞价", self.name()))
    }
    fn northbound(&self) -> Result<NorthboundFlow, String> {
        Err(format!("{} 不支持北向资金", self.name()))
    }
    fn margin_market(&self) -> Result<MarginSummary, String> {
        Err(format!("{} 不支持两融汇总", self.name()))
    }
    fn margin_stock(&self, _symbol: &str) -> Result<MarginStock, String> {
        Err(format!("{} 不支持个股两融", self.name()))
    }
    fn financial_history(&self, _symbol: &str, _limit: usize) -> Result<Vec<PitFinancial>, String> {
        Err(format!("{} 不支持历史财务", self.name()))
    }
}

/// 单能力降级链：按顺序尝试，失败后 8 秒内跳过该源，并记录健康状态。
pub struct ProviderChain {
    capability: &'static str,
    providers: Vec<Box<dyn MarketDataProvider>>,
    failures: Mutex<HashMap<&'static str, (i64, String)>>,
    status: Mutex<HashMap<&'static str, SourceStatus>>,
}

impl ProviderChain {
    pub fn new(capability: &'static str, providers: Vec<Box<dyn MarketDataProvider>>) -> Self {
        Self {
            capability,
            providers,
            failures: Mutex::new(HashMap::new()),
            status: Mutex::new(HashMap::new()),
        }
    }

    pub fn names(&self) -> Vec<&'static str> {
        self.providers.iter().map(|p| p.name()).collect()
    }

    pub fn capability(&self) -> &'static str {
        self.capability
    }

    pub fn statuses(&self) -> Vec<SourceStatus> {
        let st = self.status.lock().unwrap_or_else(|e| e.into_inner());
        let mut out: Vec<SourceStatus> = self
            .providers
            .iter()
            .map(|p| {
                st.get(p.name()).cloned().unwrap_or(SourceStatus {
                    name: p.name().to_string(),
                    capability: self.capability.to_string(),
                    ok: true,
                    latency_ms: 0,
                    last_ok: String::new(),
                    last_error: String::new(),
                })
            })
            .collect();
        for s in &mut out {
            s.capability = self.capability.to_string();
        }
        out
    }

    pub fn call<T>(&self, f: impl FnMut(&dyn MarketDataProvider) -> Result<T, String>) -> Result<T, String> {
        self.call_with_clock(f, crate::util::now_ts)
    }

    fn call_with_clock<T>(
        &self,
        mut f: impl FnMut(&dyn MarketDataProvider) -> Result<T, String>,
        now_ts: impl Fn() -> i64,
    ) -> Result<T, String> {
        let mut errors = Vec::new();
        for p in &self.providers {
            let name = p.name();
            {
                let failures = self.failures.lock().unwrap_or_else(|e| e.into_inner());
                if let Some((ts, _)) = failures.get(name) {
                    if now_ts() - *ts < 8 {
                        errors.push(format!("{name}: 熔断跳过"));
                        continue;
                    }
                }
            }
            let start = std::time::Instant::now();
            match f(p.as_ref()) {
                Ok(v) => {
                    let ms = start.elapsed().as_millis() as u64;
                    {
                        let mut failures = self.failures.lock().unwrap_or_else(|e| e.into_inner());
                        failures.remove(name);
                    }
                    {
                        let mut st = self.status.lock().unwrap_or_else(|e| e.into_inner());
                        st.insert(
                            name,
                            SourceStatus {
                                name: name.to_string(),
                                capability: self.capability.to_string(),
                                ok: true,
                                latency_ms: ms,
                                last_ok: crate::util::now_str(),
                                last_error: String::new(),
                            },
                        );
                    }
                    return Ok(v);
                }
                Err(e) => {
                    let ms = start.elapsed().as_millis() as u64;
                    {
                        let mut failures = self.failures.lock().unwrap_or_else(|e| e.into_inner());
                        failures.insert(name, (now_ts(), e.clone()));
                    }
                    {
                        let mut st = self.status.lock().unwrap_or_else(|e| e.into_inner());
                        st.insert(
                            name,
                            SourceStatus {
                                name: name.to_string(),
                                capability: self.capability.to_string(),
                                ok: false,
                                latency_ms: ms,
                                last_ok: String::new(),
                                last_error: e.clone(),
                            },
                        );
                    }
                    errors.push(format!("{name}: {e}"));
                }
            }
        }
        Err(errors.join(" | "))
    }
}

#[test]
fn cooldown_starts_when_provider_fails() {
    let chain = ProviderChain::new("kline", vec![
        Box::new(eastmoney::EastmoneyProvider::new(None)),
        Box::new(tencent::TencentProvider::new(None)),
    ]);
    let primary = chain.names()[0];
    let time = std::cell::Cell::new(0);
    let now = || time.get();
    let result = chain.call_with_clock(|p| {
        if p.name() == primary {
            time.set(10);
            Err("timeout".into())
        } else {
            Ok(p.name())
        }
    }, now);
    let fallback = result.unwrap();
    assert_ne!(fallback, primary);
    let select = |p: &dyn MarketDataProvider| Ok(p.name());
    assert_eq!(chain.call_with_clock(select, now).unwrap(), fallback);
    time.set(18);
    assert_eq!(chain.call_with_clock(select, now).unwrap(), primary);
}

/// 按能力分链的 DataHub：上层只依赖此结构，不感知具体源。
pub struct DataHub {
    pub quote: ProviderChain,
    pub kline: ProviderChain,
    pub intraday: ProviderChain,
    /// 全市场快照 / 涨停池 / 龙虎榜 / 交易日历（东财）。
    pub market: ProviderChain,
    /// 行业/概念板块（东财 → 腾讯）。
    pub boards: ProviderChain,
    /// 个股资金流（腾讯含当日实时 → 东财日线）。
    pub flow: ProviderChain,
    pub news: ProviderChain,
    pub fundamentals: ProviderChain,
}

impl DataHub {
    pub fn new(proxy: Option<&str>) -> Self {
        let tc = tencent::TencentProvider::new(proxy);
        let em = eastmoney::EastmoneyProvider::new(proxy);
        let em2 = eastmoney::EastmoneyProvider::new(proxy);
        let em3 = eastmoney::EastmoneyProvider::new(proxy);
        let em4 = eastmoney::EastmoneyProvider::new(proxy);
        let em5 = eastmoney::EastmoneyProvider::new(proxy);
        let em6 = eastmoney::EastmoneyProvider::new(proxy);
        let em7 = eastmoney::EastmoneyProvider::new(proxy);
        let em_flow = eastmoney::EastmoneyProvider::new(proxy);
        let sina = sina::SinaProvider::new(proxy);
        Self {
            quote: ProviderChain::new("quote", vec![Box::new(tc.clone()), Box::new(em), Box::new(sina)]),
            kline: ProviderChain::new("kline", vec![Box::new(em2), Box::new(tc.clone())]),
            intraday: ProviderChain::new("intraday", vec![Box::new(em3), Box::new(tc.clone())]),
            market: ProviderChain::new("market", vec![Box::new(em4), Box::new(tc.clone())]),
            boards: ProviderChain::new("boards", vec![Box::new(em7), Box::new(tc.clone())]),
            flow: ProviderChain::new("flow", vec![Box::new(tc.clone()), Box::new(em_flow)]),
            news: ProviderChain::new("news", vec![Box::new(em5)]),
            fundamentals: ProviderChain::new("fundamentals", vec![Box::new(em6)]),
        }
    }

    pub fn all_statuses(&self) -> Vec<SourceStatus> {
        let mut out = Vec::new();
        for chain in [&self.quote, &self.kline, &self.intraday, &self.market, &self.boards, &self.flow, &self.news, &self.fundamentals] {
            out.extend(chain.statuses());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct StubNews {
        stock_result: Result<Vec<NewsItem>, String>,
        ann_result: Result<Vec<NewsItem>, String>,
        stock_calls: AtomicUsize,
        ann_calls: AtomicUsize,
    }

    impl StubNews {
        fn new(stock_result: Result<Vec<NewsItem>, String>, ann_result: Result<Vec<NewsItem>, String>) -> Self {
            Self {
                stock_result,
                ann_result,
                stock_calls: AtomicUsize::new(0),
                ann_calls: AtomicUsize::new(0),
            }
        }
    }

    impl MarketDataProvider for StubNews {
        fn name(&self) -> &'static str {
            "stub"
        }

        fn stock_news(&self, _symbol: &str) -> Result<Vec<NewsItem>, String> {
            self.stock_calls.fetch_add(1, Ordering::SeqCst);
            self.stock_result.clone()
        }

        fn announcements(&self, _symbol: Option<&str>) -> Result<Vec<NewsItem>, String> {
            self.ann_calls.fetch_add(1, Ordering::SeqCst);
            self.ann_result.clone()
        }
    }

    fn news_item(title: &str) -> NewsItem {
        NewsItem { title: title.into(), ..Default::default() }
    }

    #[test]
    fn default_news_requests_announcements_once_when_stock_news_fails() {
        let p = StubNews::new(Err("stock failed".into()), Ok(vec![news_item("公告A")]));
        let items = p.news(Some("600519")).unwrap();
        assert_eq!(p.stock_calls.load(Ordering::SeqCst), 1);
        assert_eq!(p.ann_calls.load(Ordering::SeqCst), 1);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "公告A");
    }

    #[test]
    fn default_news_preserves_normal_and_failure_behavior() {
        let ok = StubNews::new(Ok(vec![news_item("新闻A")]), Ok(vec![news_item("公告A")]));
        let items = ok.news(Some("600519")).unwrap();
        assert_eq!(ok.stock_calls.load(Ordering::SeqCst), 1);
        assert_eq!(ok.ann_calls.load(Ordering::SeqCst), 1);
        let titles: Vec<&str> = items.iter().map(|n| n.title.as_str()).collect();
        assert_eq!(titles, vec!["新闻A", "公告A"]);

        let stock_only = StubNews::new(Ok(vec![news_item("新闻A")]), Err("ann failed".into()));
        let items = stock_only.news(Some("600519")).unwrap();
        assert_eq!(stock_only.stock_calls.load(Ordering::SeqCst), 1);
        assert_eq!(stock_only.ann_calls.load(Ordering::SeqCst), 1);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "新闻A");

        let both_err = StubNews::new(Err("stock failed".into()), Err("ann failed".into()));
        assert_eq!(both_err.news(Some("600519")).unwrap_err(), "stock failed");
        assert_eq!(both_err.stock_calls.load(Ordering::SeqCst), 1);
        assert_eq!(both_err.ann_calls.load(Ordering::SeqCst), 1);

        let empty_ann = StubNews::new(Err("stock failed".into()), Ok(Vec::new()));
        assert_eq!(empty_ann.news(Some("600519")).unwrap_err(), "stub 无个股新闻/公告");
        assert_eq!(empty_ann.ann_calls.load(Ordering::SeqCst), 1);

        let empty_stock = StubNews::new(Ok(Vec::new()), Err("ann failed".into()));
        assert_eq!(empty_stock.news(Some("600519")).unwrap_err(), "stub 无个股新闻/公告");
        assert_eq!(empty_stock.ann_calls.load(Ordering::SeqCst), 1);
    }
}
