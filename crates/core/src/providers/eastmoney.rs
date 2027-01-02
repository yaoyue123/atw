//! 东方财富公开数据接口集合（push2 / push2his / push2ex / datacenter / report / notice / search）。
//! 覆盖：实时行情、K线、分时、全市场快照、涨停/炸板/跌停/昨日涨停池、板块与资金流、
//! 龙虎榜、7x24 快讯、个股新闻、公告、研报、F10（公司概况/财务/股东/分红/核心题材）与股票搜索。

use crate::domain::*;
use crate::providers::http::{num, text, url_encode, HttpClient};
use crate::providers::MarketDataProvider;
use crate::util::{index_secid, limit_pct, normalize_symbol, now_str, secid, today_str};
use serde_json::Value;

/// 从快讯标题/摘要中识别 A 股 6 位代码（仅接受常见板块首位数字，避免误识别日期与金额）。
fn extract_stock_code(text: &str) -> Option<String> {
    let b = text.as_bytes();
    let mut i = 0usize;
    while i + 6 <= b.len() {
        if b[i..i + 6].iter().all(|c| c.is_ascii_digit()) {
            let left_ok = i == 0 || !b[i - 1].is_ascii_digit();
            let right_ok = i + 6 == b.len() || !b[i + 6].is_ascii_digit();
            if left_ok && right_ok && matches!(b[i], b'0' | b'3' | b'6' | b'8' | b'4' | b'9') {
                return Some(text[i..i + 6].to_string());
            }
            i += 6;
        } else {
            i += 1;
        }
    }
    None
}

const QUOTE_REFERER: &str = "https://quote.eastmoney.com/";
const DC_REFERER: &str = "https://emweb.securities.eastmoney.com/";

#[derive(Clone)]
pub struct EastmoneyProvider {
    client: HttpClient,
}

impl EastmoneyProvider {
    pub fn new(proxy: Option<&str>) -> Self {
        Self { client: HttpClient::new(proxy) }
    }

    pub fn get_json(&self, url: &str, referer: Option<&str>) -> Result<Value, String> {
        self.client.get_json(url, referer)
    }

    fn push_json(&self, path_and_query: &str) -> Result<Value, String> {
        let hosts = ["https://push2.eastmoney.com", "https://push2delay.eastmoney.com", "https://82.push2.eastmoney.com"];
        let mut last_err = String::new();
        for host in hosts {
            let url = format!("{host}{path_and_query}");
            match self.client.get_json(&url, Some(QUOTE_REFERER)) {
                Ok(v) => return Ok(v),
                Err(e) => last_err = format!("{host}: {e}"),
            }
        }
        Err(last_err)
    }

    fn pushhis_json(&self, path_and_query: &str) -> Result<Value, String> {
        let host = "https://push2his.eastmoney.com";
        self.client.get_json(&format!("{host}{path_and_query}"), Some(QUOTE_REFERER))
            .map_err(|e| format!("{host}: {e}"))
    }

    /// datacenter（HSF10）通用查询。
    fn dc_f10(&self, report: &str, columns: &str, filter: &str, sort: Option<&str>, page_size: usize) -> Result<Vec<Value>, String> {
        let mut url = format!(
            "https://datacenter.eastmoney.com/securities/api/data/v1/get?source=HSF10&client=PC&reportName={report}&columns={columns}&pageNumber=1&pageSize={page_size}&filter={}",
            url_encode(filter)
        );
        if let Some(s) = sort {
            url.push_str(&format!("&sortColumns={s}&sortTypes=-1"));
        }
        url.push_str(&format!("&v={}", crate::util::now_ts()));
        let v = self.client.get_json(&url, Some(DC_REFERER))?;
        if v.get("success").and_then(|x| x.as_bool()) == Some(false) {
            return Err(text(&v, "message"));
        }
        Ok(v.pointer("/result/data").and_then(|d| d.as_array()).cloned().unwrap_or_default())
    }

    fn dc_web(&self, report: &str, columns: &str, filter: &str, sort_columns: &str, sort_types: &str, page_size: usize) -> Result<Vec<Value>, String> {
        let mut url = format!(
            "https://datacenter-web.eastmoney.com/api/data/v1/get?source=WEB&client=WEB&reportName={report}&columns={columns}&pageNumber=1&pageSize={page_size}&sortColumns={sort_columns}&sortTypes={sort_types}"
        );
        if !filter.is_empty() {
            url.push_str(&format!("&filter={}", url_encode(filter)));
        }
        let v = self.client.get_json(&url, Some("https://data.eastmoney.com/"))?;
        if v.get("success").and_then(|x| x.as_bool()) == Some(false) {
            return Err(text(&v, "message"));
        }
        Ok(v.pointer("/result/data").and_then(|d| d.as_array()).cloned().unwrap_or_default())
    }

    pub fn latest_trade_date(&self) -> Result<String, String> {
        // 腾讯指数日线（通常比东财更稳定）→ 东财上证指数日线 → 最近工作日兜底。
        let tencent = "https://web.ifzq.gtimg.cn/appstock/app/newfqkline/get?param=sh000001,day,,,3,qfq";
        if let Ok(v) = self.client.get_json(tencent, Some("https://gu.qq.com/")) {
            if let Some(arr) = v.pointer("/data/sh000001/qfqday").or_else(|| v.pointer("/data/sh000001/day")).and_then(|d| d.as_array()) {
                if let Some(last) = arr.last().and_then(|r| r.as_array()).and_then(|r| r.first()).and_then(|x| x.as_str()) {
                    if last.len() >= 10 {
                        return Ok(last[..10].to_string());
                    }
                }
            }
        }
        let url = "https://push2his.eastmoney.com/api/qt/stock/kline/get?secid=1.000001&klt=101&fqt=1&lmt=3&end=20500101&fields1=f1,f2,f3,f4,f5,f6&fields2=f51,f52,f53,f54,f55,f56,f57,f58,f59,f60,f61";
        if let Ok(v) = self.client.get_json(url, Some(QUOTE_REFERER)) {
            if let Some(last) = v.pointer("/data/klines").and_then(|d| d.as_array()).and_then(|a| a.last()).and_then(|x| x.as_str()) {
                if last.len() >= 10 {
                    return Ok(last[..10].to_string());
                }
            }
        }
        let mut d = chrono::Local::now().date_naive();
        while d.format("%u").to_string().parse::<u32>().unwrap_or(1) >= 6 {
            d -= chrono::Duration::days(1);
        }
        Ok(d.format("%Y-%m-%d").to_string())
    }

    fn fetch_universe_page(&self, page: usize) -> Result<(Vec<Value>, usize), String> {
        let url = format!(
            "https://push2.eastmoney.com/api/qt/clist/get?pn={page}&pz=100&po=1&np=1&fltt=2&invt=2&fid=f12&ut=bd1d9ddb04089700cf9c27f6f7426281&fs=m:0+t:6,m:0+t:80,m:1+t:2,m:1+t:23,m:0+t:81+s:2048&fields=f2,f3,f4,f5,f6,f7,f8,f9,f10,f12,f13,f14,f15,f16,f17,f18,f20,f21,f23,f24,f25,f62,f100,f184"
        );
        let mut last = String::new();
        for host in ["https://push2.eastmoney.com", "https://push2delay.eastmoney.com"] {
            let u = url.replace("https://push2.eastmoney.com", host);
            match self.client.get_json(&u, Some(QUOTE_REFERER)) {
                Ok(v) => {
                    let total = v.pointer("/data/total").and_then(|t| t.as_u64()).unwrap_or(0) as usize;
                    let rows = v.pointer("/data/diff").and_then(|d| d.as_array()).cloned().unwrap_or_default();
                    return Ok((rows, total));
                }
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    pub fn limit_pools_on(&self, date: &str) -> Result<LimitPools, String> {
        let base = |path: &str, sort: &str| {
            format!(
                "https://push2ex.eastmoney.com/{path}?ut=7eea3edcaed734bea9cbfc24409ed989&dpt=wz.ztzt&Pageindex=0&pagesize=500&date={date}&sort={sort}"
            )
        };
        let zt = self.client.get_json(&base("getTopicZTPool", "fbt:asc"), Some(QUOTE_REFERER))?;
        let zb = self.client.get_json(&base("getTopicZBPool", "fbt:asc"), Some(QUOTE_REFERER)).unwrap_or(Value::Null);
        let dt = self.client.get_json(&base("getTopicDTPool", "fund:asc"), Some(QUOTE_REFERER)).unwrap_or(Value::Null);
        let yzt = self.client.get_json(&base("getYesterdayZTPool", "zs:desc"), Some(QUOTE_REFERER)).unwrap_or(Value::Null);
        let zt_pool = zt.pointer("/data/pool").and_then(|p| p.as_array()).cloned().unwrap_or_default();
        if zt_pool.is_empty() && zt.get("rc").and_then(|r| r.as_i64()).unwrap_or(-1) != 0 {
            return Err(format!("涨停池返回异常: {zt}"));
        }
        let parse_pool = |root: &Value, kind: u8| -> Vec<LimitUpStock> {
            let pool = root.pointer("/data/pool").and_then(|p| p.as_array()).cloned().unwrap_or_default();
            pool.iter()
                .filter_map(|v| parse_limit_row(v, kind))
                .collect()
        };
        let mut limit_up = parse_pool(&zt, 0);
        let broken = parse_pool(&zb, 1);
        let limit_down = parse_pool(&dt, 2);
        let yesterday_limit_up = parse_pool(&yzt, 3);
        // 同花顺涨停揭秘：补充真实涨停原因/几天几板/封板类型（失败时保留东财行业字段）。
        if let Ok(reasons) = self.ths_limit_reasons(date) {
            for s in &mut limit_up {
                if let Some((reason, days, boards)) = reasons.get(&s.symbol) {
                    if !reason.is_empty() {
                        s.reason = reason.clone();
                    }
                    if !boards.is_empty() {
                        s.boards = boards.clone();
                    }
                    s.days = *days;
                }
            }
        }
        Ok(LimitPools { date: date.to_string(), limit_up, broken, limit_down, yesterday_limit_up })
    }

    fn ths_limit_reasons(&self, date: &str) -> Result<std::collections::HashMap<String, (String, u32, String)>, String> {
        let url = format!(
            "https://data.10jqka.com.cn/dataapi/limit_up/limit_up_pool?page=1&limit=500&field=199112,10,9001,330323,330324,330325,9002,330329,133971,133970,1968584,3475914,9003,9004&filter=HS,GEM2STAR&order_field=330324&order_type=0&date={date}"
        );
        let v = self.client.get_json(&url, Some("https://data.10jqka.com.cn/"))?;
        let info = v.pointer("/data/info").and_then(|d| d.as_array()).cloned().unwrap_or_default();
        let mut out = std::collections::HashMap::new();
        for row in &info {
            let code = normalize_symbol(&text(row, "code"));
            if code.is_empty() {
                continue;
            }
            let reason = text(row, "reason_type");
            let boards = text(row, "high_days");
            let days = boards
                .split('天')
                .next()
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(0);
            out.insert(code, (reason, days, boards));
        }
        if out.is_empty() {
            Err("同花顺涨停原因为空".into())
        } else {
            Ok(out)
        }
    }

    pub fn boards_by_kind(&self, kind: &str, limit: usize) -> Result<Vec<BoardInfo>, String> {
        let fs = if kind == "concept" { "m:90+t:3" } else { "m:90+t:2" };
        let url = format!(
            "https://push2.eastmoney.com/api/qt/clist/get?pn=1&pz={limit}&po=1&np=1&fltt=2&invt=2&fid=f3&ut=bd1d9ddb04089700cf9c27f6f7426281&fs={fs}&fields=f2,f3,f8,f12,f14,f62,f104,f105,f128,f136,f140,f109,f160,f24,f184"
        );
        let v = self.push_json(url.trim_start_matches("https://push2.eastmoney.com"))?;
        let rows = v.pointer("/data/diff").and_then(|d| d.as_array()).cloned().unwrap_or_default();
        let mut out: Vec<BoardInfo> = rows
            .iter()
            .filter_map(|row| {
                let code = text(row, "f12");
                let name = text(row, "f14");
                if name.is_empty() {
                    return None;
                }
                let pct = num(row, "f3");
                let up = num(row, "f104").max(0.0) as u32;
                let down = num(row, "f105").max(0.0) as u32;
                let main_ratio = num(row, "f184");
                let up_ratio = if up + down > 0 { up as f64 / (up + down) as f64 } else { 0.5 };
                let heat = (50.0 + pct * 6.0 + (up_ratio - 0.5) * 40.0 + main_ratio * 0.35).clamp(0.0, 100.0);
                let stage = if pct >= 3.0 && up_ratio > 0.7 {
                    "主升"
                } else if pct >= 1.2 && up_ratio >= 0.55 {
                    "发酵"
                } else if pct >= -0.8 {
                    "轮动"
                } else if pct >= -2.5 {
                    "分歧"
                } else {
                    "退潮"
                };
                Some(BoardInfo {
                    code,
                    name,
                    kind: kind.to_string(),
                    value: num(row, "f2"),
                    change_pct: pct,
                    change_5d: num(row, "f109"),
                    change_20d: num(row, "f24"),
                    turnover: num(row, "f8"),
                    up_count: up,
                    down_count: down,
                    leader: text(row, "f128"),
                    leader_code: text(row, "f140"),
                    leader_pct: num(row, "f136"),
                    main_net: num(row, "f62"),
                    main_ratio,
                    heat,
                    stage: stage.to_string(),
                })
            })
            .collect();
        if out.is_empty() {
            return Err(format!("东财 {kind} 板块为空"));
        }
        out.sort_by(|a, b| b.change_pct.partial_cmp(&a.change_pct).unwrap_or(std::cmp::Ordering::Equal));
        Ok(out)
    }

    fn f10_impl(&self, symbol: &str) -> Result<F10Snapshot, String> {
        let s = normalize_symbol(symbol);
        if s.is_empty() {
            return Err("无效代码".into());
        }
        let sec = format!("{}.{}", s, if s.starts_with('6') || s.starts_with("688") || s.starts_with("689") { "SH" } else if s.starts_with("92") || s.starts_with('4') || s.starts_with('8') { "BJ" } else { "SZ" });
        let filter_sec = format!("(SECUCODE=\"{sec}\")");
        let filter_code = format!("(SECURITY_CODE=\"{s}\")");

        let (quote_res, profile_res, main_res, qtr_res, dupont_res, cash_res, div_res, hold_res, theme_res, lock_res) = std::thread::scope(|scope| {
            let p1 = scope.spawn(|| self.quotes(std::slice::from_ref(&s)));
            let p2 = scope.spawn(|| self.dc_f10("RPT_F10_ORG_BASICINFO", "ALL", &filter_sec, None, 1));
            let p3 = scope.spawn(|| self.dc_f10("RPT_PCF10_FINANCEMAINFINADATA", "ALL", &filter_sec, Some("REPORT_DATE"), 1));
            let p4 = scope.spawn(|| self.dc_f10("RPT_F10_QTR_MAINFINADATA", "ALL", &filter_sec, Some("REPORT_DATE"), 8));
            let p5 = scope.spawn(|| self.dc_f10("RPT_F10_FINANCE_DUPONT", "ALL", &filter_sec, Some("REPORT_DATE"), 8));
            let p6 = scope.spawn(|| self.dc_f10("RPT_DMSK_FN_CASHFLOW", "ALL", &filter_sec, Some("REPORT_DATE"), 8));
            let p7 = scope.spawn(|| self.dc_f10("RPT_SHAREBONUS_DET", "ALL", &filter_code, Some("REPORT_DATE"), 12));
            let p8 = scope.spawn(|| self.dc_f10("RPT_F10_EH_FREEHOLDERS", "ALL", &filter_sec, Some("END_DATE"), 12));
            let p9 = scope.spawn(|| self.dc_f10("RPT_F10_CORETHEME_BOARDTYPE", "ALL", &format!("{filter_sec}(IS_PRECISE=\"1\")"), Some("BOARD_RANK"), 12));
            let p10 = scope.spawn(|| self.dc_f10("RPT_LIFT_STAGE", "FREE_DATE,LIMITED_STOCK_TYPE,FREE_SHARES_NUM,FREE_RATIO", &filter_code, Some("FREE_DATE"), 12));
            (
                p1.join().unwrap_or_else(|_| Err("quote thread panic".into())),
                p2.join().unwrap_or_else(|_| Err("profile thread panic".into())),
                p3.join().unwrap_or_else(|_| Err("mainfin thread panic".into())),
                p4.join().unwrap_or_else(|_| Err("qtr thread panic".into())),
                p5.join().unwrap_or_else(|_| Err("dupont thread panic".into())),
                p6.join().unwrap_or_else(|_| Err("cashflow thread panic".into())),
                p7.join().unwrap_or_else(|_| Err("dividend thread panic".into())),
                p8.join().unwrap_or_else(|_| Err("holders thread panic".into())),
                p9.join().unwrap_or_else(|_| Err("themes thread panic".into())),
                p10.join().unwrap_or_else(|_| Err("lockup thread panic".into())),
            )
        });

        let quote = quote_res.ok().and_then(|v| v.into_iter().next());
        let profile_row = profile_res.unwrap_or_default().into_iter().next();
        let main_row = main_res.map_err(|e| format!("财务主指标获取失败: {e}"))?.into_iter().next().ok_or_else(|| "财报主指标为空".to_string())?;
        let qtr = qtr_res.unwrap_or_default();
        let dupont = dupont_res.unwrap_or_default();
        let cash = cash_res.unwrap_or_default();
        let div_rows = div_res.unwrap_or_default();
        let hold_rows = hold_res.unwrap_or_default();
        let theme_rows = theme_res.unwrap_or_default();
        let lock_rows = lock_res.unwrap_or_default();

        let price = quote.as_ref().map(|q| q.price).unwrap_or(0.0);
        let cap = quote.as_ref().map(|q| q.market_cap).unwrap_or(0.0);
        let float_cap = quote.as_ref().map(|q| q.float_cap).unwrap_or(0.0);
        let pe = quote.as_ref().map(|q| q.pe).unwrap_or(0.0);
        let pb = quote.as_ref().map(|q| q.pb).unwrap_or(0.0);

        let report_date = text(&main_row, "REPORT_DATE").chars().take(10).collect::<String>();
        let report_type = text(&main_row, "REPORT_TYPE");
        let eps = num(&main_row, "EPSJB");
        let bvps = num(&main_row, "BPS");
        let roe = num(&main_row, "ROEJQ");
        let gross_margin = num(&main_row, "XSMLL");
        let debt_ratio = num(&main_row, "ZCFZL");
        let revenue_latest = num(&main_row, "TOTAL_OPERATEINCOME");
        let net_profit_latest = num(&main_row, "PARENT_NETPROFIT");
        let deducted = num(&main_row, "KCFJCXSYJLR");
        let sales_yoy = num(&main_row, "TOTALOPERATEREVETZ");
        let profit_yoy = num(&main_row, "PARENTNETPROFITTZ");
        let ocf_ps = num(&main_row, "MGJYXJJE");
        let total_shares = num(&main_row, "TOTAL_SHARE");
        let float_shares = num(&main_row, "FREE_SHARE");

        let q_sales_yoy = qtr.first().map(|r| num(r, "TOTALOPERATEREVETZ")).unwrap_or(0.0);
        let q_profit_yoy = qtr.first().map(|r| num(r, "PARENTNETPROFITTZ")).unwrap_or(0.0);
        let qtr_revenue: f64 = qtr.iter().take(4).map(|r| num(r, "TOTALOPERATEREVE")).sum();
        let qtr_profit: f64 = qtr.iter().take(4).map(|r| num(r, "PARENTNETPROFIT")).sum();
        let revenue_ttm = if qtr_revenue > 0.0 { qtr_revenue } else { revenue_latest };
        let profit_ttm = if qtr_profit != 0.0 { qtr_profit } else { net_profit_latest };
        let net_margin = qtr.first().map(|r| num(r, "NET_PROFIT_RATIO")).unwrap_or_else(|| if revenue_latest > 0.0 { net_profit_latest / revenue_latest * 100.0 } else { 0.0 });

        // 单季度 OCF：现金流表为年内累计值，按同一年度季度差分得到单季，再滚动 4 季得到 TTM。
        let mut cash_rows: Vec<&Value> = cash.iter().collect();
        cash_rows.sort_by(|a, b| text(b, "REPORT_DATE").cmp(&text(a, "REPORT_DATE")));
        let mut ocf_singles: Vec<f64> = Vec::new();
        for (i, row) in cash_rows.iter().enumerate() {
            let d = text(row, "REPORT_DATE");
            let year = d.chars().take(4).collect::<String>();
            let month = d.chars().skip(5).take(2).collect::<String>();
            let cum = num(row, "NETCASH_OPERATE");
            let single = if month == "03" {
                cum
            } else {
                let prev = cash_rows.iter().skip(i + 1).find(|r| {
                    let pd = text(r, "REPORT_DATE");
                    pd.chars().take(4).collect::<String>() == year && text(r, "REPORT_DATE") < d
                });
                match prev {
                    Some(pr) => cum - num(pr, "NETCASH_OPERATE"),
                    None => cum,
                }
            };
            ocf_singles.push(single);
        }
        let ocf_ttm = if ocf_singles.len() >= 4 {
            ocf_singles.iter().take(4).sum()
        } else if total_shares > 0.0 && ocf_ps != 0.0 {
            let q = match report_date.chars().skip(5).take(2).collect::<String>().as_str() {
                "03" => 1.0,
                "06" => 2.0,
                "09" => 3.0,
                _ => 4.0,
            };
            ocf_ps * total_shares * 4.0 / q
        } else {
            0.0
        };
        // OCF 同比：同报告期累计值对比。
        let ocf_yoy = {
            let latest = cash_rows.first().map(|r| num(r, "NETCASH_OPERATE")).unwrap_or(0.0);
            let latest_date = cash_rows.first().map(|r| text(r, "REPORT_DATE")).unwrap_or_default();
            let mmdd = latest_date.chars().skip(5).take(5).collect::<String>();
            let prev = cash_rows.iter().find(|r| {
                let d = text(r, "REPORT_DATE");
                d != latest_date && d.chars().skip(5).take(5).collect::<String>() == mmdd
            });
            match prev {
                Some(p) if num(p, "NETCASH_OPERATE").abs() > 1e-6 => (latest / num(p, "NETCASH_OPERATE") - 1.0) * 100.0,
                _ => 0.0,
            }
        };
        let assets = dupont.first().map(|r| num(r, "TOTAL_ASSETS")).unwrap_or(0.0);
        let liabilities = dupont.first().map(|r| num(r, "TOTAL_LIABILITIES")).unwrap_or(0.0);
        let mut debt_ratio_effective = debt_ratio;
        if debt_ratio_effective == 0.0 && assets > 0.0 {
            debt_ratio_effective = liabilities / assets * 100.0;
        }

        // 近 365 天现金分红（每股）计算真实股息率。
        let today = today_str();
        let today_naive = chrono::NaiveDate::parse_from_str(&today, "%Y-%m-%d").ok();
        let mut dividends = Vec::new();
        let mut cash_ttm_per_share = 0.0;
        for row in &div_rows {
            let ex = text(row, "EX_DIVIDEND_DATE").chars().take(10).collect::<String>();
            let cash10 = num(row, "PRETAX_BONUS_RMB");
            dividends.push(DividendRecord {
                report_date: text(row, "REPORT_DATE").chars().take(10).collect(),
                ex_date: ex.clone(),
                notice_date: text(row, "NOTICE_DATE").chars().take(10).collect(),
                plan: text(row, "IMPL_PLAN_PROFILE"),
                cash_per_10: cash10,
                progress: text(row, "ASSIGN_PROGRESS"),
            });
            if cash10 > 0.0 {
                let recent = match (today_naive, chrono::NaiveDate::parse_from_str(&ex, "%Y-%m-%d").ok()) {
                    (Some(t), Some(e)) => (t - e).num_days() <= 365 && e <= t,
                    _ => dividends.len() <= 2,
                };
                if recent {
                    cash_ttm_per_share += cash10 / 10.0;
                }
            }
        }
        let div_yield = if price > 0.0 { cash_ttm_per_share / price * 100.0 } else { 0.0 };
        let ps = if cap > 0.0 && revenue_ttm > 0.0 { cap / revenue_ttm } else { 0.0 };
        let pcf = if cap > 0.0 && ocf_ttm > 0.0 { cap / ocf_ttm } else { 0.0 };
        let ocf_margin = if revenue_ttm > 0.0 { ocf_ttm / revenue_ttm * 100.0 } else { 0.0 };

        let name = quote.as_ref().map(|q| q.name.clone()).unwrap_or_else(|| text(&main_row, "SECURITY_NAME_ABBR"));
        let board = Board::from_symbol(&s);
        let industry = quote
            .as_ref()
            .map(|q| q.industry.clone())
            .filter(|x| !x.is_empty())
            .or_else(|| profile_row.as_ref().map(|r| text(r, "EM2016")))
            .unwrap_or_default();
        let fundamentals = Fundamentals {
            cap,
            float_cap,
            pe,
            pb,
            ps,
            pcf,
            div_yield,
            roe,
            gross_margin,
            net_margin,
            sales_yoy,
            profit_yoy,
            q_sales_yoy,
            q_profit_yoy,
            ocf_margin,
            assets,
            liabilities,
            profit_ttm,
            ocf_ttm,
            profit_growth242: profit_yoy,
            ocf_growth242: ocf_yoy,
            industry: industry.clone(),
            st: name.to_uppercase().contains("ST") || name.contains('退'),
            board,
            report_date: report_date.clone(),
            report_type,
            eps,
            bvps,
            revenue_ttm,
            net_profit: net_profit_latest,
            deducted_profit: deducted,
            total_shares,
            float_shares,
        };

        let mut profile = profile_row.map(|r| {
            let concepts: Vec<String> = text(&r, "BLGAINIAN").split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
            CompanyProfile {
                symbol: s.clone(),
                name: name.clone(),
                full_name: text(&r, "ORG_NAME"),
                industry: industry.clone(),
                region: text(&r, "PROVINCE").if_empty_then(text(&r, "REGIONBK")),
                profile: text(&r, "ORG_PROFILE"),
                main_business: text(&r, "MAIN_BUSINESS"),
                business_scope: text(&r, "BUSINESS_SCOPE"),
                chairman: text(&r, "CHAIRMAN"),
                control_holder: text(&r, "CONTROL_HOLDER"),
                control_ratio: num(&r, "CONTROL_DIRECT_RATIO"),
                listing_date: text(&r, "LISTING_DATE").chars().take(10).collect(),
                found_date: text(&r, "FOUND_DATE").chars().take(10).collect(),
                reg_capital: num(&r, "REG_CAPITAL"),
                address: text(&r, "REG_ADDRESS"),
                website: text(&r, "ORG_WEB"),
                employees: num(&r, "TOTAL_NUM"),
                concepts: concepts.clone(),
                source: "eastmoney:f10".into(),
            }
        });

        let holders: Vec<HolderItem> = hold_rows
            .iter()
            .map(|r| HolderItem {
                report_date: text(r, "END_DATE").chars().take(10).collect(),
                name: text(r, "HOLDER_NAME"),
                hold_num: num(r, "HOLD_NUM"),
                hold_ratio: num(r, "FREE_HOLDNUM_RATIO"),
                change: text(r, "HOLD_NUM_CHANGE"),
                rank: num(r, "HOLDER_RANK") as u32,
                holder_type: text(r, "HOLDER_TYPE"),
            })
            .collect();
        if let Some(p) = profile.as_mut() {
            if p.control_ratio <= 0.0 {
                p.control_ratio = holders.first().map(|h| h.hold_ratio).unwrap_or(0.0);
            }
        }
        let core_themes: Vec<CoreTheme> = theme_rows
            .iter()
            .map(|r| CoreTheme {
                code: text(r, "NEW_BOARD_CODE"),
                name: text(r, "BOARD_NAME"),
                reason: text(r, "SELECTED_BOARD_REASON"),
                rank: num(r, "BOARD_RANK") as u32,
            })
            .collect();
        let lockups: Vec<LockupItem> = lock_rows
            .iter()
            .map(|r| LockupItem {
                free_date: text(r, "FREE_DATE").chars().take(10).collect(),
                stock_type: text(r, "LIMITED_STOCK_TYPE"),
                shares: num(r, "FREE_SHARES_NUM"),
                ratio: num(r, "FREE_RATIO"),
            })
            .collect();

        // 财务历史（用于 F10 展示）：合并杜邦表与现金流表。
        let mut history = Vec::new();
        for row in dupont.iter().take(8) {
            let d = text(row, "REPORT_DATE");
            let date_only = d.chars().take(10).collect::<String>();
            let qrow = qtr.iter().find(|q| text(q, "REPORT_DATE").starts_with(&date_only));
            let crow = cash_rows.iter().find(|c| text(c, "REPORT_DATE").starts_with(&date_only));
            history.push(FundamentalHistory {
                report_date: date_only.clone(),
                report_type: text(row, "REPORT_TYPE"),
                revenue: num(row, "TOTAL_OPERATE_INCOME"),
                net_profit: num(row, "PARENT_NETPROFIT"),
                ocf: crow.map(|c| num(c, "NETCASH_OPERATE")).unwrap_or(0.0),
                roe: num(row, "ROE"),
                gross_margin: qrow.map(|q| num(q, "GROSS_PROFIT_RATIO")).unwrap_or(0.0),
                debt_ratio: num(row, "DEBT_ASSET_RATIO"),
                sales_yoy: qrow.map(|q| num(q, "TOTALOPERATEREVETZ")).unwrap_or(0.0),
                profit_yoy: qrow.map(|q| num(q, "PARENTNETPROFITTZ")).unwrap_or(0.0),
            });
        }

        Ok(F10Snapshot {
            symbol: s,
            fundamentals: Some(fundamentals),
            history,
            profile,
            holders,
            dividends,
            core_themes,
            lockups,
            source: "eastmoney:datacenter(F10)".into(),
            fetched_at: now_str(),
        })
    }

    pub fn snapshot_quotes(&self, symbols: &[String]) -> Result<Vec<Quote>, String> {
        self.quotes(symbols)
    }
}

trait StringExt {
    fn if_empty_then(self, other: String) -> String;
}
impl StringExt for String {
    fn if_empty_then(self, other: String) -> String {
        if self.is_empty() { other } else { self }
    }
}

fn parse_limit_row(v: &Value, kind: u8) -> Option<LimitUpStock> {
    let code = normalize_symbol(&text(v, "c"));
    let name = text(v, "n");
    if code.is_empty() || name.is_empty() {
        return None;
    }
    let time = |key: &str| -> String {
        let x = num(v, key) as i64;
        if x <= 0 {
            String::new()
        } else {
            format!("{:02}:{:02}", x / 10000, (x / 100) % 100)
        }
    };
    let zttj = v.get("zttj");
    let days = zttj.and_then(|z| z.get("days")).and_then(|x| x.as_u64()).unwrap_or(0) as u32;
    let boards = match (days, zttj.and_then(|z| z.get("ct")).and_then(|x| x.as_u64()).unwrap_or(0)) {
        (0, _) => String::new(),
        (d, c) => format!("{d}天{c}板"),
    };
    let streak = match kind {
        3 => num(v, "ylbc").max(num(v, "lbc")).max(1.0) as u32,
        2 => num(v, "days").max(1.0) as u32,
        _ => num(v, "lbc").max(1.0) as u32,
    };
    let first_time = if kind == 3 { time("yfbt") } else { time("fbt") };
    let first_time = if first_time.is_empty() { time("lbt") } else { first_time };
    let last_time = time("lbt");
    let open_times = if kind == 2 { num(v, "oc") as u32 } else { num(v, "zbc") as u32 };
    Some(LimitUpStock {
        symbol: code,
        name,
        price: num(v, "p") / 1000.0,
        change_pct: num(v, "zdp"),
        streak,
        first_time,
        last_time,
        open_times,
        industry: text(v, "hybk"),
        reason: text(v, "hybk"),
        seal_amount: num(v, "fund"),
        turnover: num(v, "hs"),
        market_cap: num(v, "ltsz") * 1e8,
        days,
        boards,
        amount: num(v, "amount"),
    })
}

fn parse_quote(v: &Value, is_idx: bool) -> Option<Quote> {
    let symbol = normalize_symbol(&text(v, "f12"));
    if symbol.is_empty() {
        return None;
    }
    let name = text(v, "f14");
    let price = num(v, "f2");
    let prev = num(v, "f18");
    if price <= 0.0 && prev <= 0.0 {
        return None;
    }
    let board = Board::from_symbol(&symbol);
    let pct = {
        let p = num(v, "f3");
        if p != 0.0 || prev <= 0.0 { p } else { (price / prev - 1.0) * 100.0 }
    };
    let lp = if is_idx { 0.0 } else { limit_pct(&symbol, &name, board) };
    let volume = num(v, "f5") * 100.0;
    let amount = num(v, "f6");
    Some(Quote {
        symbol,
        name,
        price,
        prev_close: prev,
        open: num(v, "f17"),
        high: num(v, "f15"),
        low: num(v, "f16"),
        change: num(v, "f4"),
        change_pct: pct,
        volume,
        amount,
        turnover: num(v, "f8"),
        amplitude: num(v, "f7"),
        pe: num(v, "f9"),
        pb: num(v, "f23"),
        market_cap: num(v, "f20"),
        float_cap: num(v, "f21"),
        volume_ratio: num(v, "f10"),
        high_limit: if lp > 0.0 { (prev * (1.0 + lp) * 100.0).round() / 100.0 } else { 0.0 },
        low_limit: if lp > 0.0 { (prev * (1.0 - lp) * 100.0).round() / 100.0 } else { 0.0 },
        is_index: is_idx,
        source: "eastmoney".into(),
        updated_at: now_str(),
        industry: text(v, "f100"),
        order_book: None,
        avg_price: if volume > 0.0 { amount / volume } else { 0.0 },
    })
}

fn parse_clist_snapshot(v: &Value) -> Option<StockSnapshot> {
    let symbol = normalize_symbol(&text(v, "f12"));
    let name = text(v, "f14");
    let price = num(v, "f2");
    if symbol.is_empty() || price <= 0.0 {
        return None;
    }
    let board = Board::from_symbol(&symbol);
    Some(StockSnapshot {
        symbol,
        name: name.clone(),
        price,
        change_pct: num(v, "f3"),
        volume: num(v, "f5") * 100.0,
        amount: num(v, "f6"),
        turnover: num(v, "f8"),
        volume_ratio: num(v, "f10"),
        pe: num(v, "f9"),
        pb: num(v, "f23"),
        ps: 0.0,
        market_cap: num(v, "f20"),
        float_cap: num(v, "f21"),
        change_60d: num(v, "f24"),
        change_20d: 0.0,
        change_5d: 0.0,
        main_net: num(v, "f62"),
        main_ratio: num(v, "f184"),
        high_20d: 0.0,
        low_20d: 0.0,
        ma5: 0.0,
        ma10: 0.0,
        ma20: 0.0,
        ma60: 0.0,
        rsi14: 0.0,
        macd_hist: 0.0,
        board,
        industry: text(v, "f100"),
        concepts: Vec::new(),
        st: name.to_uppercase().contains("ST") || name.contains('退'),
        div_yield: 0.0,
        roe: 0.0,
        sales_yoy: 0.0,
        profit_yoy: 0.0,
        net_margin: 0.0,
    })
}

impl EastmoneyProvider {
    fn fetch_xuangu_page(&self, page: usize) -> Result<(Vec<StockSnapshot>, usize), String> {
        let sty = "SECUCODE,SECURITY_CODE,SECURITY_NAME_ABBR,NEW_PRICE,CHANGE_RATE,VOLUME_RATIO,HIGH_PRICE,LOW_PRICE,PRE_CLOSE_PRICE,VOLUME,DEAL_AMOUNT,TURNOVERRATE,PE9,PBNEWMRQ,TOTAL_MARKET_CAP,CIRCULATION_MARKET_CAP,MARKET,CONCEPT,INDUSTRY,TOTAL_SHARES,FREE_SHARES";
        let filter = "(MARKET in (\"上交所主板\",\"深交所主板\",\"深交所创业板\",\"上交所科创板\",\"北京证券交易所\",\"上交所风险警示板\",\"深交所风险警示板\"))";
        let url = format!(
            "https://data.eastmoney.com/dataapi/xuangu/list?st=CHANGE_RATE&sr=-1&ps=500&p={}&sty={}&filter={}&source=SELECT_SECURITIES&client=WEB&hyversion=v2",
            page, sty, url_encode(filter)
        );
        let v = self.client.get_json(&url, Some("https://data.eastmoney.com/xuangu/"))?;
        let result = v.get("result").ok_or_else(|| "东财选股列表无 result".to_string())?;
        let total = result.get("count").and_then(|c| c.as_u64()).unwrap_or(0) as usize;
        let rows = result.get("data").and_then(|d| d.as_array()).cloned().unwrap_or_default();
        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            let symbol = normalize_symbol(&text(r, "SECURITY_CODE"));
            let name = text(r, "SECURITY_NAME_ABBR");
            let price = num(r, "NEW_PRICE");
            if symbol.is_empty() || price <= 0.0 {
                continue;
            }
            let total_cap = num(r, "TOTAL_MARKET_CAP");
            let free_shares = num(r, "FREE_SHARES");
            let float_cap = if free_shares > 0.0 && price > 0.0 { free_shares * price } else { total_cap };
            let concepts = r
                .get("CONCEPT")
                .and_then(|c| c.as_array())
                .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect::<Vec<_>>())
                .unwrap_or_default();
            out.push(StockSnapshot {
                symbol: symbol.clone(),
                name: name.clone(),
                price,
                change_pct: num(r, "CHANGE_RATE"),
                volume: num(r, "VOLUME") * 100.0,
                amount: num(r, "DEAL_AMOUNT"),
                turnover: num(r, "TURNOVERRATE"),
                volume_ratio: num(r, "VOLUME_RATIO"),
                pe: num(r, "PE9"),
                pb: num(r, "PBNEWMRQ"),
                ps: 0.0,
                market_cap: total_cap,
                float_cap,
                change_60d: 0.0,
                change_20d: 0.0,
                change_5d: 0.0,
                main_net: 0.0,
                main_ratio: 0.0,
                high_20d: 0.0,
                low_20d: 0.0,
                ma5: 0.0,
                ma10: 0.0,
                ma20: 0.0,
                ma60: 0.0,
                rsi14: 0.0,
                macd_hist: 0.0,
                board: Board::from_symbol(&symbol),
                industry: text(r, "INDUSTRY"),
                concepts,
                st: name.to_uppercase().contains("ST") || name.contains('退'),
                div_yield: 0.0,
                roe: 0.0,
                sales_yoy: 0.0,
                profit_yoy: 0.0,
                net_margin: 0.0,
            });
        }
        Ok((out, total))
    }

    fn universe_xuangu(&self) -> Result<Vec<StockSnapshot>, String> {
        let (first, total) = self.fetch_xuangu_page(1)?;
        let pages = if total > 0 { ((total + 499) / 500).min(20) } else { 1 };
        let mut all = first;
        if pages > 1 {
            let me = self.clone();
            let results: Vec<Result<(usize, Vec<StockSnapshot>), String>> = std::thread::scope(|scope| {
                let mut handles = Vec::new();
                for page in 2..=pages {
                    let me = me.clone();
                    handles.push(scope.spawn(move || {
                        let mut last = String::new();
                        for attempt in 0..3 {
                            match me.fetch_xuangu_page(page) {
                                Ok((rows, _)) => return Ok((page, rows)),
                                Err(e) => {
                                    last = e;
                                    std::thread::sleep(std::time::Duration::from_millis(200 * (attempt + 1) as u64));
                                }
                            }
                        }
                        Err(format!("选股列表第{page}页失败: {last}"))
                    }));
                }
                handles.into_iter().map(|h| h.join().unwrap_or_else(|_| Err("分页线程异常".into()))).collect()
            });
            let mut pages_data: Vec<(usize, Vec<StockSnapshot>)> = results.into_iter().filter_map(|r| r.ok()).collect();
            pages_data.sort_by_key(|(p, _)| *p);
            for (_, rows) in pages_data {
                all.extend(rows);
            }
        }
        let mut seen = std::collections::HashSet::new();
        all.retain(|s| seen.insert(s.symbol.clone()));
        if all.len() < 1000 {
            return Err(format!("全市场快照仅获取 {} 只，数据不完整", all.len()));
        }
        Ok(all)
    }
}

impl EastmoneyProvider {
    fn fetch_kline_sec(&self, sec: &str, period: Period, limit: usize) -> Result<Vec<Bar>, String> {
        let url = format!(
            "/api/qt/stock/kline/get?secid={}&klt={}&fqt=1&lmt={}&end=20500101&fields1=f1,f2,f3,f4,f5,f6&fields2=f51,f52,f53,f54,f55,f56,f57,f58,f59,f60,f61",
            sec,
            period.klt(),
            limit.clamp(10, 640)
        );
        let json = self.pushhis_json(&url)?;
        let lines = json
            .pointer("/data/klines")
            .and_then(|d| d.as_array())
            .cloned()
            .ok_or_else(|| "东财K线无数据".to_string())?;
        let mut bars = Vec::with_capacity(lines.len());
        for item in &lines {
            let Some(line) = item.as_str() else { continue };
            let parts: Vec<&str> = line.split(',').collect();
            if parts.len() < 11 {
                continue;
            }
            let f = |i: usize| parts[i].parse::<f64>().unwrap_or(0.0);
            bars.push(Bar {
                date: parts[0].to_string(),
                open: f(1),
                close: f(2),
                high: f(3),
                low: f(4),
                volume: f(5) * 100.0,
                amount: f(6),
                turnover: f(10),
                change_pct: f(8),
                amplitude: f(7),
                volume_ratio: 0.0,
            });
        }
        if bars.is_empty() {
            return Err("东财K线解析为空".into());
        }
        Ok(bars)
    }
}

impl MarketDataProvider for EastmoneyProvider {
    fn name(&self) -> &'static str {
        "eastmoney"
    }

    fn quotes(&self, symbols: &[String]) -> Result<Vec<Quote>, String> {
        let mut out = Vec::new();
        for chunk in symbols.chunks(50) {
            let secids: Vec<String> = chunk.iter().filter_map(|s| {
                let s = normalize_symbol(s);
                if s.is_empty() { None } else { Some(secid(&s)) }
            }).collect();
            if secids.is_empty() {
                continue;
            }
            let url = format!(
                "/api/qt/ulist.np/get?fltt=2&invt=2&secids={}&fields=f2,f3,f4,f5,f6,f7,f8,f9,f10,f12,f13,f14,f15,f16,f17,f18,f20,f21,f23,f24,f25,f62,f100,f184",
                secids.join(",")
            );
            let json = self.push_json(&url)?;
            let diff = json.pointer("/data/diff").and_then(|d| d.as_array()).cloned().unwrap_or_default();
            for item in &diff {
                if let Some(q) = parse_quote(item, false) {
                    out.push(q);
                }
            }
        }
        if out.is_empty() {
            return Err("东财行情返回为空".into());
        }
        Ok(out)
    }

    fn indices(&self) -> Result<Vec<Quote>, String> {
        let secids: Vec<String> = INDEX_SYMBOLS.iter().map(|s| index_secid(s)).collect();
        let url = format!(
            "/api/qt/ulist.np/get?fltt=2&invt=2&secids={}&fields=f2,f3,f4,f5,f6,f7,f8,f9,f10,f12,f13,f14,f15,f16,f17,f18,f20,f21,f23,f24,f25,f62,f100,f184",
            secids.join(",")
        );
        let json = self.push_json(&url)?;
        let diff = json.pointer("/data/diff").and_then(|d| d.as_array()).cloned().unwrap_or_default();
        let mut out = Vec::new();
        for item in &diff {
            if let Some(mut q) = parse_quote(item, true) {
                q.is_index = true;
                q.order_book = None;
                out.push(q);
            }
        }
        if out.is_empty() {
            return Err("东财指数返回为空".into());
        }
        Ok(out)
    }

    fn kline(&self, symbol: &str, period: Period, limit: usize) -> Result<Vec<Bar>, String> {
        let s = normalize_symbol(symbol);
        let sec = if matches!(s.as_str(), "000300" | "000905" | "000852" | "000688" | "000016" | "399001" | "399006" | "899050") {
            index_secid(&s)
        } else {
            secid(&s)
        };
        self.fetch_kline_sec(&sec, period, limit)
    }

    fn index_kline(&self, symbol: &str, period: Period, limit: usize) -> Result<Vec<Bar>, String> {
        let s = normalize_symbol(symbol);
        self.fetch_kline_sec(&index_secid(&s), period, limit)
    }

    fn intraday(&self, symbol: &str) -> Result<Intraday, String> {
        let s = normalize_symbol(symbol);
        let sec = secid(&s);
        let url = format!(
            "/api/qt/stock/trends2/get?secid={sec}&fields1=f1,f2,f3,f4,f5,f6,f7,f8,f9,f10,f11,f12,f13&fields2=f51,f52,f53,f54,f55,f56,f57,f58&ndays=1&iscr=0"
        );
        let json = self.pushhis_json(&url)?;
        let data = json.get("data").ok_or_else(|| "东财分时无数据".to_string())?;
        let prev_close = num(data, "preClose");
        let trends = data.get("trends").and_then(|t| t.as_array()).cloned().unwrap_or_default();
        let mut points = Vec::with_capacity(trends.len());
        let mut date = String::new();
        for row in &trends {
            let Some(line) = row.as_str() else { continue };
            let p: Vec<&str> = line.split(',').collect();
            if p.len() < 8 {
                continue;
            }
            let ts = p[0];
            let f = |i: usize| p[i].parse::<f64>().unwrap_or(0.0);
            if date.is_empty() && ts.len() >= 10 {
                date = ts[..10].to_string();
            }
            let time = if ts.len() >= 16 { ts[11..16].to_string() } else { ts.to_string() };
            points.push(MinutePoint {
                time,
                price: f(2),
                avg_price: f(7),
                volume: f(5) * 100.0,
                amount: f(6),
            });
        }
        if points.is_empty() {
            return Err("东财分时解析为空".into());
        }
        Ok(Intraday { symbol: s, date, prev_close, points, source: "eastmoney".into() })
    }

    fn universe(&self) -> Result<Vec<StockSnapshot>, String> {
        match self.universe_xuangu() {
            Ok(v) => Ok(v),
            Err(e1) => {
                let (first, total) = self.fetch_universe_page(1)?;
                let total_pages = if total > 0 { ((total + 99) / 100).min(70) } else { 1 };
                let mut all: Vec<StockSnapshot> = first.iter().filter_map(parse_clist_snapshot).collect();
                if total_pages > 1 {
                    let me = self.clone();
                    let results: Vec<Result<(usize, Vec<StockSnapshot>), String>> = std::thread::scope(|scope| {
                        let mut handles = Vec::new();
                        for page in 2..=total_pages {
                            let me = me.clone();
                            handles.push(scope.spawn(move || {
                                let mut last = String::new();
                                for attempt in 0..3 {
                                    match me.fetch_universe_page(page) {
                                        Ok((rows, _)) => return Ok((page, rows.iter().filter_map(parse_clist_snapshot).collect())),
                                        Err(e) => {
                                            last = e;
                                            std::thread::sleep(std::time::Duration::from_millis(150 * (attempt + 1) as u64));
                                        }
                                    }
                                }
                                Err(format!("第{page}页失败: {last}"))
                            }));
                        }
                        handles.into_iter().map(|h| h.join().unwrap_or_else(|_| Err("分页线程异常".into()))).collect()
                    });
                    let mut pages_data: Vec<(usize, Vec<StockSnapshot>)> = results.into_iter().filter_map(|r| r.ok()).collect();
                    pages_data.sort_by_key(|(p, _)| *p);
                    for (_, rows) in pages_data {
                        all.extend(rows);
                    }
                }
                let mut seen = std::collections::HashSet::new();
                all.retain(|s| seen.insert(s.symbol.clone()));
                if all.is_empty() {
                    Err(format!("全市场快照候选源失败：选股列表 {e1}；行情列表为空"))
                } else {
                    Ok(all)
                }
            }
        }
    }

    fn market_snapshot(&self) -> Result<Vec<StockSnapshot>, String> {
        self.universe()
    }

    fn limit_pools(&self) -> Result<LimitPools, String> {
        let date = self.latest_trade_date().unwrap_or_else(|_| crate::util::today_str());
        self.limit_pools_on(&date.replace('-', ""))
    }

    fn limit_up_pool(&self) -> Result<Vec<LimitUpStock>, String> {
        self.limit_pools().map(|p| p.limit_up)
    }

    fn boards(&self) -> Result<Vec<BoardInfo>, String> {
        let mut out = self.boards_by_kind("industry", 60)?;
        if let Ok(mut concepts) = self.boards_by_kind("concept", 80) {
            out.append(&mut concepts);
        }
        Ok(out)
    }

    fn themes(&self) -> Result<Vec<ThemeInfo>, String> {
        let boards = self.boards()?;
        let mut out: Vec<ThemeInfo> = Vec::new();
        for b in boards {
            if out.iter().any(|t| t.name == b.name) {
                continue;
            }
            out.push(ThemeInfo {
                name: b.name.clone(),
                change_pct: b.change_pct,
                heat: b.heat,
                up_count: b.up_count,
                leader: if b.leader.is_empty() { b.leader_code.clone() } else { b.leader.clone() },
                stage: b.stage.clone(),
                reason: format!(
                    "{}板块，涨跌 {:+.2}%，涨 {} / 跌 {}，主力净流入 {}，龙头 {} {:+.2}%",
                    if b.kind == "concept" { "概念" } else { "行业" },
                    b.change_pct,
                    b.up_count,
                    b.down_count,
                    crate::util::money(b.main_net),
                    b.leader,
                    b.leader_pct
                ),
            });
        }
        out.sort_by(|a, b| b.heat.partial_cmp(&a.heat).unwrap_or(std::cmp::Ordering::Equal));
        Ok(out)
    }

    fn money_flow(&self, symbol: &str) -> Result<MoneyFlow, String> {
        let s = normalize_symbol(symbol);
        let sec = secid(&s);
        let url = format!(
            "/api/qt/stock/fflow/daykline/get?secid={sec}&lmt=60&klt=101&fields1=f1,f2,f3,f7&fields2=f51,f52,f53,f54,f55,f56,f57"
        );
        let json = self.pushhis_json(&url)?;
        let lines = json.pointer("/data/klines").and_then(|d| d.as_array()).cloned().unwrap_or_default();
        let mut history: Vec<FlowPoint> = Vec::new();
        for item in &lines {
            let Some(line) = item.as_str() else { continue };
            let p: Vec<&str> = line.split(',').collect();
            if p.len() < 6 {
                continue;
            }
            let f = |i: usize| p[i].parse::<f64>().unwrap_or(0.0);
            history.push(FlowPoint {
                date: p[0].to_string(),
                main: f(1),
                small: f(2),
                medium: f(3),
                large: f(4),
                super_large: f(5),
            });
        }
        if history.is_empty() {
            return Err("东财资金流为空".into());
        }
        // daykline 通常按日期倒序；统一为最新在前。
        history.sort_by(|a, b| b.date.cmp(&a.date));
        let latest = history[0].clone();
        history.truncate(20);
        Ok(MoneyFlow { symbol: s, latest, history, source: "eastmoney:fflow".into(), updated_at: now_str() })
    }

    fn lhb_seats(&self, symbol: &str, date: &str) -> Result<Vec<LhbSeat>, String> {
        let s = normalize_symbol(symbol);
        if s.is_empty() || date.len() < 10 {
            return Err("龙虎榜席位需要股票代码与日期".into());
        }
        let filter = format!("(TRADE_DATE='{}')(SECURITY_CODE=\"{}\")", &date[..10], s);
        let mut out: Vec<LhbSeat> = Vec::new();
        for (report, side, sort_col) in [
            ("RPT_BILLBOARD_DAILYDETAILSBUY", "买入", "BUY"),
            ("RPT_BILLBOARD_DAILYDETAILSSELL", "卖出", "SELL"),
        ] {
            let rows = self.dc_web(report, "OPERATEDEPT_NAME,BUY,SELL,NET", &filter, sort_col, "-1", 6)?;
            for r in &rows {
                let name = text(r, "OPERATEDEPT_NAME");
                if name.is_empty() {
                    continue;
                }
                out.push(LhbSeat {
                    symbol: s.clone(),
                    date: date[..10].to_string(),
                    name,
                    buy: num(r, "BUY"),
                    sell: num(r, "SELL"),
                    net: num(r, "NET"),
                    side: side.to_string(),
                });
            }
        }
        if out.is_empty() {
            return Err("该股当日无龙虎榜席位明细".into());
        }
        Ok(out)
    }

    fn lhb(&self, date: Option<&str>) -> Result<Vec<LhbItem>, String> {
        let filter = match date {
            Some(d) if d.len() >= 10 => format!("(TRADE_DATE<='{d}')(TRADE_DATE>='{d}')"),
            _ => String::new(),
        };
        let columns = "SECURITY_CODE,SECURITY_NAME_ABBR,TRADE_DATE,EXPLAIN,CLOSE_PRICE,CHANGE_RATE,BILLBOARD_NET_AMT,BILLBOARD_BUY_AMT,BILLBOARD_SELL_AMT,BILLBOARD_DEAL_AMT,ACCUM_AMOUNT,DEAL_NET_RATIO,DEAL_AMOUNT_RATIO,TURNOVERRATE,FREE_MARKET_CAP,EXPLANATION,D1_CLOSE_ADJCHRATE,D5_CLOSE_ADJCHRATE";
        let rows = self.dc_web(
            "RPT_DAILYBILLBOARD_DETAILSNEW",
            columns,
            &filter,
            "TRADE_DATE,TURNOVERRATE",
            "-1,-1",
            80,
        )?;
        let mut out: Vec<LhbItem> = rows
            .iter()
            .map(|r| LhbItem {
                symbol: normalize_symbol(&text(r, "SECURITY_CODE")),
                name: text(r, "SECURITY_NAME_ABBR"),
                date: text(r, "TRADE_DATE").chars().take(10).collect(),
                close: num(r, "CLOSE_PRICE"),
                change_pct: num(r, "CHANGE_RATE"),
                net_buy: num(r, "BILLBOARD_NET_AMT"),
                buy: num(r, "BILLBOARD_BUY_AMT"),
                sell: num(r, "BILLBOARD_SELL_AMT"),
                amount: num(r, "BILLBOARD_DEAL_AMT").max(num(r, "ACCUM_AMOUNT")),
                turnover: num(r, "TURNOVERRATE"),
                reason: text(r, "EXPLANATION"),
                explanation: text(r, "EXPLAIN"),
                d1_pct: num(r, "D1_CLOSE_ADJCHRATE"),
                d5_pct: num(r, "D5_CLOSE_ADJCHRATE"),
            })
            .collect();
        if out.is_empty() {
            return Err("东财龙虎榜为空".into());
        }
        // 同一股票同一交易日可能因多个上榜原因出现多行：合并为一行，原因/解读去重拼接。
        let mut merged: Vec<LhbItem> = Vec::new();
        for mut item in out {
            if let Some(prev) = merged.iter_mut().find(|x| x.symbol == item.symbol && x.date == item.date) {
                for extra in [item.reason, item.explanation] {
                    if !extra.is_empty() && !prev.reason.contains(&extra) && !prev.explanation.contains(&extra) {
                        if !prev.reason.is_empty() {
                            prev.reason.push_str("；");
                        }
                        prev.reason.push_str(&extra);
                    }
                }
                if item.net_buy.abs() > prev.net_buy.abs() {
                    prev.net_buy = item.net_buy;
                    prev.buy = item.buy;
                    prev.sell = item.sell;
                }
                continue;
            }
            item.reason = item.reason.trim().to_string();
            item.explanation = item.explanation.trim().to_string();
            merged.push(item);
        }
        let mut out = merged;
        out.sort_by(|a, b| b.net_buy.partial_cmp(&a.net_buy).unwrap_or(std::cmp::Ordering::Equal));
        Ok(out)
    }

    fn fast_news(&self) -> Result<Vec<NewsItem>, String> {
        let url = format!(
            "https://np-weblist.eastmoney.com/comm/web/getFastNewsList?client=web&biz=web_724&fastColumn=102&sortEnd=&pageSize=50&req_trace={}",
            crate::util::now_ts()
        );
        match self.client.get_json(&url, Some("https://kuaixun.eastmoney.com/")) {
            Ok(v) => {
                let list = v.pointer("/data/fastNewsList").and_then(|d| d.as_array()).cloned().unwrap_or_default();
                let out: Vec<NewsItem> = list
                    .iter()
                    .filter_map(|r| {
                        let title = text(r, "title");
                        let summary = text(r, "summary");
                        let title = if title.is_empty() { summary.chars().take(60).collect() } else { title };
                        if title.is_empty() {
                            return None;
                        }
                        let sym = extract_stock_code(&format!("{} {}", title, summary));
                        Some(NewsItem {
                            title,
                            summary,
                            source: "东方财富 7x24".into(),
                            time: text(r, "showTime"),
                            url: String::new(),
                            symbol: sym,
                        })
                    })
                    .collect();
                if !out.is_empty() {
                    return Ok(out);
                }
                self.cls_telegraph()
            }
            Err(_) => self.cls_telegraph(),
        }
    }

    fn stock_news(&self, symbol: &str) -> Result<Vec<NewsItem>, String> {
        let code = normalize_symbol(symbol);
        let param = serde_json::json!({
            "uid": "",
            "keyword": code,
            "type": ["cmsArticleWebOld"],
            "client": "web",
            "clientType": "web",
            "clientVersion": "curr",
            "param": {"cmsArticleWebOld": {"searchScope": "default", "sort": "default", "pageIndex": 1, "pageSize": 20, "preTag": "", "postTag": ""}}
        });
        let url = format!(
            "https://search-api-web.eastmoney.com/search/jsonp?cb=ostock&param={}",
            url_encode(&param.to_string())
        );
        let v = self.client.get_json(&url, Some("https://so.eastmoney.com/"))?;
        let arr = v.pointer("/result/cmsArticleWebOld").and_then(|d| d.as_array()).cloned().unwrap_or_default();
        let out: Vec<NewsItem> = arr
            .iter()
            .filter_map(|r| {
                let title = text(r, "title");
                if title.is_empty() {
                    return None;
                }
                Some(NewsItem {
                    title,
                    summary: text(r, "content").chars().take(160).collect(),
                    source: text(r, "mediaName").if_empty_then("东方财富".into()),
                    time: text(r, "date"),
                    url: text(r, "url"),
                    symbol: Some(code.clone()),
                })
            })
            .collect();
        if out.is_empty() {
            return Err("东财个股新闻为空".into());
        }
        Ok(out)
    }

    fn announcements(&self, symbol: Option<&str>) -> Result<Vec<NewsItem>, String> {
        let single = symbol.map(normalize_symbol);
        if let Some(code) = single {
            let url = format!(
                "https://np-anotice-stock.eastmoney.com/api/security/ann?sr=-1&page_size=20&page_index=1&ann_type=A&client_source=web&stock_list={code}"
            );
            let v = self.client.get_json(&url, Some("https://data.eastmoney.com/"))?;
            let list = v.pointer("/data/list").and_then(|d| d.as_array()).cloned().unwrap_or_default();
            let out: Vec<NewsItem> = list
                .iter()
                .filter_map(|r| {
                    let title = text(r, "title");
                    if title.is_empty() {
                        return None;
                    }
                    let art = text(r, "art_code");
                    let column = r.pointer("/columns/0/column_name").and_then(|c| c.as_str()).unwrap_or("").to_string();
                    Some(NewsItem {
                        title,
                        summary: column,
                        source: "东方财富公告".into(),
                        time: text(r, "notice_date").replace('T', " "),
                        url: format!("https://data.eastmoney.com/notices/detail/{code}/{art}.html"),
                        symbol: Some(code.clone()),
                    })
                })
                .collect();
            if out.is_empty() {
                return Err("东财公告为空".into());
            }
            return Ok(out);
        }
        // 无代码：取市场最新公告（沪深京全部，不带 stock_list 过滤）。
        let url = "https://np-anotice-stock.eastmoney.com/api/security/ann?sr=-1&page_size=40&page_index=1&ann_type=SHA,CYB,SZA,BJA&client_source=web".to_string();
        let v = self.client.get_json(&url, Some("https://data.eastmoney.com/"))?;
        let list = v.pointer("/data/list").and_then(|d| d.as_array()).cloned().unwrap_or_default();
        let out: Vec<NewsItem> = list
            .iter()
            .filter_map(|r| {
                let title = text(r, "title");
                if title.is_empty() {
                    return None;
                }
                let codes = r.get("codes").and_then(|c| c.as_array()).cloned().unwrap_or_default();
                let code = codes.first().map(|c| text(c, "stock_code")).unwrap_or_default();
                let art = text(r, "art_code");
                Some(NewsItem {
                    title,
                    summary: r.pointer("/columns/0/column_name").and_then(|c| c.as_str()).unwrap_or("").to_string(),
                    source: "东方财富公告".into(),
                    time: text(r, "notice_date").replace('T', " "),
                    url: if code.is_empty() { String::new() } else { format!("https://data.eastmoney.com/notices/detail/{code}/{art}.html") },
                    symbol: if code.is_empty() { None } else { Some(code) },
                })
            })
            .collect();
        if out.is_empty() {
            return Err("东财公告为空".into());
        }
        Ok(out)
    }

    fn reports(&self, symbol: Option<&str>, kind: &str) -> Result<Vec<ResearchReportItem>, String> {
        let (q_type, code) = match kind {
            "stock" => ("0", normalize_symbol(symbol.unwrap_or(""))),
            "industry" => ("1", "*".into()),
            "macro" => ("2", "*".into()),
            _ => ("0", normalize_symbol(symbol.unwrap_or(""))),
        };
        if kind == "stock" && code.is_empty() {
            return Err("个股研报需要股票代码".into());
        }
        let end = today_str();
        let begin = chrono::Local::now().date_naive() - chrono::Duration::days(365);
        let url = format!(
            "https://reportapi.eastmoney.com/report/list?pageSize=30&pageNo=1&qType={q_type}&industryCode=*&code={code}&beginTime={begin}&endTime={end}"
        );
        let v = self.client.get_json(&url, Some("https://data.eastmoney.com/"))?;
        let rows = v.get("data").and_then(|d| d.as_array()).cloned().unwrap_or_default();
        let out: Vec<ResearchReportItem> = rows
            .iter()
            .filter_map(|r| {
                let title = text(r, "title");
                if title.is_empty() {
                    return None;
                }
                let info = text(r, "infoCode");
                Some(ResearchReportItem {
                    title,
                    stock_name: text(r, "stockName"),
                    stock_code: normalize_symbol(&text(r, "stockCode")),
                    org: text(r, "orgSName").if_empty_then(text(r, "orgName")),
                    publish_date: text(r, "publishDate").chars().take(10).collect(),
                    rating: text(r, "emRatingName").if_empty_then(text(r, "ratingName")),
                    prev_rating: text(r, "lastEmRatingName"),
                    industry: text(r, "industryName"),
                    researcher: text(r, "researcher"),
                    info_code: info.clone(),
                    url: if info.is_empty() { String::new() } else { format!("https://data.eastmoney.com/report/info/{info}.html") },
                    eps_this_year: num(r, "predictThisYearEps"),
                    pe_this_year: num(r, "predictThisYearPe"),
                    kind: kind.to_string(),
                })
            })
            .collect();
        if out.is_empty() {
            return Err("东财研报为空".into());
        }
        Ok(out)
    }

    fn f10(&self, symbol: &str) -> Result<F10Snapshot, String> {
        self.f10_impl(symbol)
    }

    fn search_stocks(&self, query: &str) -> Result<Vec<StockSnapshot>, String> {
        let q = query.trim();
        if q.is_empty() {
            return Err("搜索关键词为空".into());
        }
        let url = format!(
            "https://searchapi.eastmoney.com/api/suggest/get?input={}&type=14&token=D43BF722C8E33BDC906FB84D85E326E8&count=12",
            url_encode(q)
        );
        let v = self.client.get_json(&url, Some("https://quote.eastmoney.com/"))?;
        let rows = v.pointer("/QuotationCodeTable/Data").and_then(|d| d.as_array()).cloned().unwrap_or_default();
        let mut out = Vec::new();
        for r in &rows {
            let cls = text(r, "Classify");
            if !cls.is_empty() && cls != "AStock" {
                continue;
            }
            let code = normalize_symbol(&text(r, "Code"));
            if code.is_empty() {
                continue;
            }
            let name = text(r, "Name");
            let board = Board::from_symbol(&code);
            out.push(StockSnapshot {
                symbol: code.clone(),
                name,
                board,
                st: text(r, "Name").to_uppercase().contains("ST"),
                ..Default::default()
            });
        }
        if out.is_empty() {
            // 数字代码直接按代码返回，交由行情接口校验。
            let code = normalize_symbol(q);
            if code.len() == 6 {
                out.push(StockSnapshot { symbol: code.clone(), name: code.clone(), board: Board::from_symbol(&code), ..Default::default() });
            }
        }
        if out.is_empty() {
            return Err("未找到匹配股票".into());
        }
        Ok(out)
    }

    fn trade_date(&self) -> Result<String, String> {
        self.latest_trade_date()
    }

    fn ticks(&self, symbol: &str, limit: usize) -> Result<TickList, String> {
        let s = normalize_symbol(symbol);
        if s.is_empty() {
            return Err("无效代码".into());
        }
        let path = format!("/api/qt/stock/details/get?secid={}&fields1=f1,f2,f3,f4&fields2=f51,f52,f53,f54,f55&pos=0", secid(&s));
        let json = self.push_json(&path)?;
        let data = json.get("data").ok_or_else(|| "东财逐笔为空".to_string())?;
        let pre_close = num(data, "prePrice");
        let lines: Vec<&str> = data
            .get("details")
            .and_then(|d| d.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str()).collect())
            .unwrap_or_default();
        let ticks = parse_tick_lines(&lines);
        if ticks.is_empty() {
            return Err("东财逐笔解析为空".into());
        }
        let take = limit.clamp(1, 10000);
        let start = ticks.len().saturating_sub(take);
        Ok(TickList {
            symbol: s,
            date: self.latest_trade_date().unwrap_or_else(|_| today_str()),
            pre_close,
            ticks: ticks[start..].to_vec(),
            source: "eastmoney".into(),
        })
    }

    fn auction(&self, symbol: &str) -> Result<AuctionData, String> {
        let s = normalize_symbol(symbol);
        if s.is_empty() {
            return Err("无效代码".into());
        }
        let path = format!("/api/qt/stock/details/get?secid={}&fields1=f1,f2,f3,f4&fields2=f51,f52,f53,f54,f55&pos=0", secid(&s));
        let json = self.push_json(&path)?;
        let data = json.get("data").ok_or_else(|| "东财集合竞价为空".to_string())?;
        let lines: Vec<&str> = data
            .get("details")
            .and_then(|d| d.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str()).collect())
            .unwrap_or_default();
        let ticks: Vec<Tick> = parse_tick_lines(&lines)
            .into_iter()
            .filter(|t| t.time.as_str() >= "09:15:00" && t.time.as_str() < "09:30:00")
            .collect();
        let last = ticks.last().cloned().unwrap_or_default();
        if ticks.is_empty() {
            return Err("当日集合竞价区间 09:15-09:30 无成交/撮合数据（非交易日或尚未开始）".into());
        }
        Ok(AuctionData {
            symbol: s,
            date: self.latest_trade_date().unwrap_or_else(|_| today_str()),
            ticks,
            final_price: last.price,
            final_volume: last.volume,
            source: "eastmoney".into(),
        })
    }

    fn northbound(&self) -> Result<NorthboundFlow, String> {
        let path = "/api/qt/kamt/get?fields1=f1,f2,f3,f4&fields2=f51,f52,f53,f54,f55&ut=b2884a393a59ad64002292a3e90d46a5";
        let json = self.push_json(path)?;
        let data = json.get("data").ok_or_else(|| "东财北向资金为空".to_string())?;
        let hk2sh = data.get("hk2sh").cloned().unwrap_or(Value::Null);
        let hk2sz = data.get("hk2sz").cloned().unwrap_or(Value::Null);
        let hk2sh_net = num(&hk2sh, "dayNetAmtIn");
        let hk2sz_net = num(&hk2sz, "dayNetAmtIn");
        let date = latest_trade_date_fallback(self);
        let history_rows = self.dc_web("RPT_MUTUAL_DEAL_HISTORY", "ALL", "", "TRADE_DATE", "-1", 20).unwrap_or_default();
        let history: Vec<NorthboundDay> = history_rows
            .iter()
            .filter_map(|r| {
                let d = text(r, "TRADE_DATE");
                if d.is_empty() {
                    return None;
                }
                Some(NorthboundDay {
                    date: d.chars().take(10).collect(),
                    fund_inflow: num(r, "FUND_INFLOW"),
                    net_deal_amt: num(r, "NET_DEAL_AMT"),
                    buy_amt: num(r, "BUY_AMT"),
                    sell_amt: num(r, "SELL_AMT"),
                    hold_market_cap: num(r, "HOLD_MARKET_CAP"),
                })
            })
            .collect();
        let any_hist = history.iter().any(|h| h.fund_inflow != 0.0 || h.net_deal_amt != 0.0 || h.buy_amt != 0.0);
        Ok(NorthboundFlow {
            date,
            hk2sh: hk2sh_net,
            hk2sz: hk2sz_net,
            total: hk2sh_net + hk2sz_net,
            hk2sh_balance: num(&hk2sh, "dayAmtRemain"),
            hk2sz_balance: num(&hk2sz, "dayAmtRemain"),
            hk2sh_threshold: num(&hk2sh, "dayAmtThreshold"),
            hk2sz_threshold: num(&hk2sz, "dayAmtThreshold"),
            history,
            history_note: if any_hist || !history_rows.is_empty() { String::new() } else { "东财历史北向明细接口暂无字段值".into() },
            source: "eastmoney:push2.kamt + datacenter".into(),
            fetched_at: now_str(),
        })
    }

    fn margin_market(&self) -> Result<MarginSummary, String> {
        let rows = self.dc_web("RPTA_RZRQ_LSHJ", "ALL", "", "DIM_DATE", "-1", 5)?;
        let row = rows.first().ok_or_else(|| "东财两融汇总为空".to_string())?;
        Ok(MarginSummary {
            date: text(row, "DIM_DATE").chars().take(10).collect(),
            financing_balance: num(row, "RZYE"),
            financing_buy: num(row, "RZMRE"),
            securities_lending_balance: num(row, "RQYE"),
            total_balance: num(row, "RZRQYE"),
            buy_amount: num(row, "RZJME"),
            lending_volume: num(row, "RQYL"),
            financing_net_buy: num(row, "RZJME"),
            balance_change_pct: num(row, "RZRQYECZ"),
            source: "eastmoney:datacenter(RPTA_RZRQ_LSHJ)".into(),
            fetched_at: now_str(),
        })
    }

    fn margin_stock(&self, symbol: &str) -> Result<MarginStock, String> {
        let s = normalize_symbol(symbol);
        if s.is_empty() {
            return Err("无效代码".into());
        }
        let filter = format!("(SCODE=\"{s}\")");
        let rows = self.dc_web("RPTA_WEB_RZRQ_GGMX", "ALL", &filter, "DATE", "-1", 5)?;
        let row = rows.first().ok_or_else(|| format!("{s} 无两融数据（可能不是两融标的）"))?;
        Ok(MarginStock {
            symbol: s,
            name: text(row, "SECNAME"),
            date: text(row, "DATE").chars().take(10).collect(),
            financing_balance: num(row, "RZYE"),
            financing_buy: num(row, "RZMRE"),
            financing_net_buy: num(row, "RZJME"),
            financing_balance_ratio: num(row, "RZYEZB"),
            securities_lending_balance: num(row, "RQYE"),
            total_balance: num(row, "RZRQYE"),
            close: num(row, "SPJ"),
            change_pct: num(row, "ZDF"),
            market: text(row, "MARKET"),
            source: "eastmoney:datacenter(RPTA_WEB_RZRQ_GGMX)".into(),
            fetched_at: now_str(),
        })
    }

    fn financial_history(&self, symbol: &str, limit: usize) -> Result<Vec<PitFinancial>, String> {
        let s = normalize_symbol(symbol);
        if s.is_empty() {
            return Err("无效代码".into());
        }
        let sec = format!("{}.{}", s, if s.starts_with('6') { "SH" } else if s.starts_with('4') || s.starts_with('8') || s.starts_with('9') { "BJ" } else { "SZ" });
        let filter = format!("(SECUCODE=\"{sec}\")");
        let rows = self.dc_f10("RPT_F10_FINANCE_MAINFINADATA", "ALL", &filter, Some("REPORT_DATE"), limit.clamp(4, 60))?;
        let mut out = Vec::new();
        for row in &rows {
            let report_date = text(row, "REPORT_DATE").chars().take(10).collect::<String>();
            if report_date.is_empty() {
                continue;
            }
            let notice_date = text(row, "NOTICE_DATE").chars().take(10).collect::<String>();
            let revenue = {
                let v = num(row, "TOTALOPERATEREVE");
                if v != 0.0 { v } else { num(row, "TOTAL_OPERATEINCOME") }
            };
            let net_profit = {
                let v = num(row, "PARENTNETPROFIT");
                if v != 0.0 { v } else { num(row, "PARENT_NETPROFIT") }
            };
            let net_margin = {
                let x = num(row, "XSJLL");
                if x != 0.0 {
                    x
                } else if revenue > 0.0 {
                    net_profit / revenue * 100.0
                } else {
                    0.0
                }
            };
            out.push(PitFinancial {
                symbol: s.clone(),
                notice_date: if notice_date.is_empty() { report_date.clone() } else { notice_date },
                report_date,
                report_type: text(row, "REPORT_TYPE"),
                revenue,
                net_profit,
                deducted_profit: num(row, "KCFJCXSYJLR"),
                eps: num(row, "EPSJB"),
                bvps: num(row, "BPS"),
                roe: num(row, "ROEJQ"),
                gross_margin: num(row, "XSMLL"),
                net_margin,
                debt_ratio: num(row, "ZCFZL"),
                revenue_yoy: num(row, "TOTALOPERATEREVETZ"),
                profit_yoy: num(row, "PARENTNETPROFITTZ"),
                ocf_ps: num(row, "MGJYXJJE"),
                total_shares: num(row, "TOTAL_SHARE"),
                float_shares: num(row, "A_FREE_SHARE").max(num(row, "FREE_SHARE")),
                source: "eastmoney:datacenter(RPT_F10_FINANCE_MAINFINADATA)".into(),
            });
        }
        if out.is_empty() {
            return Err(format!("{s} 历史财务为空"));
        }
        Ok(out)
    }
}

fn latest_trade_date_fallback(p: &EastmoneyProvider) -> String {
    let today = today_str();
    p.latest_trade_date().unwrap_or(today)
}

/// 解析东财逐笔：`时间,价格,手数,笔数,方向(1买/2卖/4集合竞价)`。
pub fn parse_tick_lines(lines: &[&str]) -> Vec<Tick> {
    let mut out = Vec::new();
    for line in lines {
        let p: Vec<&str> = line.split(',').collect();
        if p.len() < 5 {
            continue;
        }
        let price = p[1].parse::<f64>().unwrap_or(0.0);
        let lots = p[2].parse::<f64>().unwrap_or(0.0);
        let trades = p[3].parse::<u32>().unwrap_or(0);
        let side = match p[4] {
            "1" => "buy",
            "2" => "sell",
            _ => "neutral",
        };
        if price <= 0.0 || lots <= 0.0 {
            continue;
        }
        let volume = lots * 100.0;
        out.push(Tick {
            time: p[0].to_string(),
            price,
            volume,
            amount: price * volume,
            side: side.to_string(),
            trades,
        });
    }
    out
}

impl EastmoneyProvider {
    fn cls_telegraph(&self) -> Result<Vec<NewsItem>, String> {
        let url = "https://www.cls.cn/api/cache?app=CailianpressWeb&name=telegraph&os=web&sv=8.7.9";
        let v = self.client.get_json(url, Some("https://www.cls.cn/"))?;
        let rows = v.pointer("/data/roll_data").and_then(|d| d.as_array()).cloned().unwrap_or_default();
        let out: Vec<NewsItem> = rows
            .iter()
            .filter_map(|r| {
                let title = text(r, "title");
                let brief = text(r, "brief");
                let title = if title.is_empty() { brief.chars().take(70).collect() } else { title };
                if title.is_empty() {
                    return None;
                }
                let ts = num(r, "ctime") as i64;
                let time = chrono::DateTime::from_timestamp(ts, 0)
                    .map(|d| d.with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).unwrap()).format("%Y-%m-%d %H:%M:%S").to_string())
                    .unwrap_or_default();
                let id = num(r, "id") as i64;
                let sym = extract_stock_code(&format!("{} {}", title, brief));
                Some(NewsItem {
                    title,
                    summary: brief,
                    source: "财联社电报".into(),
                    time,
                    url: format!("https://www.cls.cn/detail/{id}"),
                    symbol: sym,
                })
            })
            .collect();
        if out.is_empty() {
            return Err("财联社电报为空".into());
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clist_fields_parse_to_real_snapshot() {
        let v = serde_json::json!({
            "f2": 388.15, "f3": -3.31, "f4": -13.28, "f5": 198819, "f6": 7865137635.92,
            "f7": 4.23, "f8": 1.8, "f9": 15.35, "f10": 1.05, "f12": "300308", "f13": 0,
            "f14": "中际旭创", "f15": 404.99, "f16": 388.01, "f17": 402.0, "f18": 401.43,
            "f20": 455011390751.0, "f21": 428627811311.0, "f23": 4.82, "f24": -58.11,
            "f25": -36.14, "f62": -1318379744.0, "f100": "通信设备", "f184": -16.76
        });
        let s = parse_clist_snapshot(&v).unwrap();
        assert_eq!(s.symbol, "300308");
        assert_eq!(s.industry, "通信设备");
        assert_eq!(s.board, Board::Gem);
        assert!((s.pe - 15.35).abs() < 1e-9);
        assert!((s.main_net + 1.318379744e9).abs() < 1.0);
        assert!((s.change_60d + 58.11).abs() < 1e-9);
        assert!(s.ma20 == 0.0, "未获取K线前不得生成技术字段");
    }

    #[test]
    fn tick_lines_parse_auction_and_sides() {
        let lines = vec![
            "09:15:02,1568.00,20,0,4",
            "09:25:02,1567.90,151,1,4",
            "09:30:05,1568.50,10,3,1",
            "09:31:01,1567.20,5,2,2",
        ];
        let ticks = parse_tick_lines(&lines);
        assert_eq!(ticks.len(), 4);
        assert_eq!(ticks[0].time, "09:15:02");
        assert_eq!(ticks[0].side, "neutral");
        assert!((ticks[0].volume - 2000.0).abs() < 1e-6);
        assert!((ticks[0].amount - 1568.0 * 2000.0).abs() < 1e-3);
        assert_eq!(ticks[2].side, "buy");
        assert_eq!(ticks[2].trades, 3);
        assert_eq!(ticks[3].side, "sell");
    }

    #[test]
    fn limit_pool_row_parses_streak_and_reason() {
        let v = serde_json::json!({
            "c": "000795", "n": "英洛华", "p": 10090, "zdp": 10.03, "amount": 1352560784,
            "ltsz": 112.6, "hs": 12.12, "lbc": 2, "fbt": 92500, "lbt": 95218,
            "fund": 139071549, "zbc": 2, "hybk": "金属新材", "zttj": {"days": 2, "ct": 2}
        });
        let s = parse_limit_row(&v, 0).unwrap();
        assert_eq!(s.symbol, "000795");
        assert!((s.price - 10.09).abs() < 1e-9);
        assert_eq!(s.streak, 2);
        assert_eq!(s.first_time, "09:25");
        assert_eq!(s.last_time, "09:52");
        assert_eq!(s.boards, "2天2板");
        assert_eq!(s.days, 2);
    }
}
