//! 持仓与组合分析（Vibe-Research 组合模块移植）。
//!
//! - 交易流水回放：移动平均成本法，坏行校验并排除
//! - 收益与风险：TWR、年化波动、最大回撤、VaR/ES（95/99）、HHI 集中度、风险贡献、相关性、行业暴露
//! - 历史大跌情景压力测试（参数化窗口，明确标注非真实历史回放）
//! 所有函数不依赖数据源，输入为价格/收益率序列，便于测试与复用。

use crate::domain::*;
use crate::util::{corr, mean, stdev};
use std::collections::HashMap;

/// 交易流水回放（移动平均成本法）。
pub fn replay_trades(
    trades: &[TradeRecord],
    prices: &HashMap<String, f64>,
    names: &HashMap<String, String>,
    initial_cash: f64,
) -> LedgerSummary {
    let mut summary = LedgerSummary {
        cash: initial_cash,
        ..Default::default()
    };
    let mut ordered: Vec<&TradeRecord> = trades.iter().collect();
    ordered.sort_by(|a, b| a.date.cmp(&b.date).then(a.id.cmp(&b.id)));
    let mut book: HashMap<String, (f64, f64)> = HashMap::new();
    for t in ordered {
        if t.qty <= 0.0 || t.price <= 0.0 || t.symbol.is_empty() {
            summary.bad_rows.push(format!("无效流水：{} {} qty={} price={}", t.date, t.symbol, t.qty, t.price));
            continue;
        }
        let e = book.entry(t.symbol.clone()).or_insert((0.0, 0.0));
        match t.side {
            TradeSide::Buy => {
                let cost = t.price * t.qty + t.fee.max(0.0);
                if cost > summary.cash + 1e-6 {
                    summary.bad_rows.push(format!("{} {} 买入金额 {:.2} 超过可用现金 {:.2}", t.date, t.symbol, cost, summary.cash));
                    continue;
                }
                summary.cash -= cost;
                let new_qty = e.0 + t.qty;
                e.1 = if new_qty > 0.0 { (e.0 * e.1 + cost) / new_qty } else { 0.0 };
                e.0 = new_qty;
            }
            TradeSide::Sell => {
                if t.qty > e.0 + 1e-6 {
                    summary.bad_rows.push(format!("{} {} 卖出数量 {:.0} 超过持仓 {:.0}", t.date, t.symbol, t.qty, e.0));
                    continue;
                }
                let proceeds = t.price * t.qty - t.fee.max(0.0);
                summary.realized_pnl += (t.price - e.1) * t.qty - t.fee.max(0.0);
                summary.cash += proceeds;
                e.0 -= t.qty;
                if e.0 <= 1e-6 {
                    *e = (0.0, 0.0);
                }
            }
        }
        summary.total_fees += t.fee.max(0.0);
    }
    let mut holdings: Vec<Holding> = Vec::new();
    let mut total_mv = 0.0;
    for (sym, (qty, avg)) in &book {
        if *qty <= 1e-6 {
            continue;
        }
        let price = prices.get(sym).copied().filter(|p| *p > 0.0).unwrap_or(*avg);
        let mv = price * qty;
        total_mv += mv;
        holdings.push(Holding {
            symbol: sym.clone(),
            name: names.get(sym).cloned().unwrap_or_else(|| sym.clone()),
            qty: *qty,
            avg_cost: *avg,
            price,
            market_value: mv,
            pnl: (price - avg) * qty,
            pnl_pct: if *avg > 0.0 { (price / avg - 1.0) * 100.0 } else { 0.0 },
            weight: 0.0,
        });
    }
    let total_asset = summary.cash + total_mv;
    for h in &mut holdings {
        h.weight = if total_asset > 0.0 { h.market_value / total_asset * 100.0 } else { 0.0 };
    }
    holdings.sort_by(|a, b| b.market_value.partial_cmp(&a.market_value).unwrap_or(std::cmp::Ordering::Equal));
    summary.holdings = holdings;
    summary.total_asset = total_asset;
    summary
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() - 1) as f64 * p.clamp(0.0, 1.0)).round() as usize;
    sorted[idx]
}

/// 组合风险体检。`returns` 为各标的日收益率序列（对齐），`industry_of` 返回行业名。
pub fn analyze(
    holdings: &[Holding],
    cash: f64,
    returns: &HashMap<String, Vec<f64>>,
    _benchmark: &[f64],
    industry_of: &dyn Fn(&str) -> String,
) -> PortfolioMetrics {
    let mut m = PortfolioMetrics::default();
    let total: f64 = cash + holdings.iter().map(|h| h.market_value).sum::<f64>();
    if total <= 0.0 || holdings.is_empty() {
        m.gaps.push("空仓或总资产为 0".into());
        return m;
    }
    let mut weights: Vec<f64> = Vec::with_capacity(holdings.len());
    let mut syms: Vec<String> = Vec::with_capacity(holdings.len());
    for h in holdings {
        weights.push(h.market_value / total);
        syms.push(h.symbol.clone());
        if !returns.contains_key(&h.symbol) {
            m.gaps.push(format!("{} 缺少收益率序列，按 0 收益处理", h.symbol));
        }
    }
    m.hhi = weights.iter().map(|w| w * w).sum();
    let mut sorted_w = weights.clone();
    sorted_w.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
    m.top3_weight = sorted_w.iter().take(3).sum::<f64>() * 100.0;
    let mut ind: HashMap<String, f64> = HashMap::new();
    for (i, h) in holdings.iter().enumerate() {
        let k = industry_of(&h.symbol);
        *ind.entry(if k.is_empty() { "未知".into() } else { k }).or_insert(0.0) += weights[i] * 100.0;
    }
    let mut ind_v: Vec<(String, f64)> = ind.into_iter().collect();
    ind_v.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    m.industry_exposure = ind_v;

    let n = returns.values().map(|v| v.len()).filter(|l| *l > 2).min().unwrap_or(0);
    if n < 10 {
        m.gaps.push("收益率序列不足 10 日，无法计算风险指标".into());
        m.symbols = syms;
        return m;
    }
    let tail = |v: &[f64]| -> Vec<f64> { v[v.len() - n..].to_vec() };
    let mut aligned: Vec<Vec<f64>> = Vec::new();
    for s in &syms {
        aligned.push(returns.get(s).map(|v| tail(v)).unwrap_or_else(|| vec![0.0; n]));
    }
    let mut port = vec![0.0; n];
    for (i, r) in aligned.iter().enumerate() {
        for t in 0..n {
            port[t] += weights[i] * r[t];
        }
    }
    let avg = mean(&port);
    let vol = stdev(&port) * 252.0_f64.sqrt();
    m.annual_vol = vol;
    let mut nav: f64 = 1.0;
    let mut peak: f64 = 1.0;
    let mut dd: f64 = 0.0;
    for r in &port {
        nav *= 1.0 + r;
        peak = peak.max(nav);
        dd = dd.min(nav / peak - 1.0);
    }
    m.total_return = nav - 1.0;
    m.twr = nav - 1.0;
    m.max_drawdown = dd;
    let days = n as f64;
    m.xirr = if nav > 0.0 { nav.powf(252.0 / days) - 1.0 } else { -1.0 };
    let mut sorted = port.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let q5 = percentile(&sorted, 0.05);
    let q1 = percentile(&sorted, 0.01);
    let es = |q: f64| -> f64 {
        let xs: Vec<f64> = sorted.iter().copied().filter(|r| *r <= q).collect();
        if xs.is_empty() { -q } else { -mean(&xs) }
    };
    m.var95 = -q5;
    m.es95 = es(q5);
    m.var99 = -q1;
    m.es99 = es(q1);
    let mut corr_m = vec![vec![0.0; syms.len()]; syms.len()];
    for i in 0..syms.len() {
        for j in 0..syms.len() {
            corr_m[i][j] = if i == j { 1.0 } else { corr(&aligned[i], &aligned[j]) };
        }
    }
    m.correlation = corr_m;
    let port_var = stdev(&port).powi(2);
    if port_var > 1e-16 {
        for i in 0..syms.len() {
            let ma = mean(&aligned[i]);
            let cov = aligned[i].iter().zip(port.iter()).map(|(a, b)| (a - ma) * (b - avg)).sum::<f64>() / (n as f64 - 1.0);
            let rc = weights[i] * cov / port_var * 100.0;
            m.risk_contributions.push((syms[i].clone(), rc));
        }
        m.risk_contributions.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    }
    m.symbols = syms;
    m
}

/// 估算个股对基准的 beta（历史收益率回归斜率）。
pub fn compute_betas(returns: &HashMap<String, Vec<f64>>, benchmark: &[f64]) -> HashMap<String, f64> {
    let mut out = HashMap::new();
    for (sym, r) in returns {
        let n = r.len().min(benchmark.len());
        if n < 10 {
            out.insert(sym.clone(), 1.0);
            continue;
        }
        let rs = &r[r.len() - n..];
        let bs = &benchmark[benchmark.len() - n..];
        let mb = mean(bs);
        let var = bs.iter().map(|b| (b - mb).powi(2)).sum::<f64>();
        let mr = mean(rs);
        let cov = rs.iter().zip(bs.iter()).map(|(a, b)| (a - mr) * (b - mb)).sum::<f64>();
        let beta = if var > 1e-16 { (cov / var).clamp(0.2, 3.0) } else { 1.0 };
        out.insert(sym.clone(), beta);
    }
    out
}

/// 历史大跌情景窗口（A 股 5 段 + 参数化日度路径）。
/// 返回 (名称, 起始, 结束, 区间总收益, 交易日数, 尾部冲击占比)。
pub fn crash_windows() -> Vec<(&'static str, &'static str, &'static str, f64, usize, f64)> {
    vec![
        ("2015 股灾去杠杆", "2015-06-12", "2015-07-08", -0.35, 18, 0.6),
        ("2016 熔断", "2016-01-04", "2016-01-28", -0.25, 18, 0.5),
        ("2018 去杠杆熊市", "2018-01-24", "2018-10-19", -0.28, 40, 0.12),
        ("2020 疫情冲击", "2020-01-23", "2020-03-23", -0.12, 36, 0.55),
        ("2021-2024 慢熊", "2021-12-13", "2024-02-05", -0.28, 60, 0.08),
    ]
}

fn crash_path(total: f64, days: usize, tail: f64) -> Vec<f64> {
    let mut path = vec![0.0; days];
    let normal_days = (days as f64 * (1.0 - tail)).round() as usize;
    let tail_days = days.saturating_sub(normal_days).max(1);
    let normal_total = (1.0 + total).sqrt() - 1.0;
    let tail_total = (1.0 + total) / (1.0 + normal_total) - 1.0;
    for (i, r) in path.iter_mut().enumerate() {
        if i < normal_days {
            *r = (1.0 + normal_total).powf(1.0 / normal_days as f64) - 1.0;
        } else {
            *r = (1.0 + tail_total).powf(1.0 / tail_days as f64) - 1.0;
        }
    }
    path
}

/// 参数化压力测试（非真实历史回放，明确标注）。
pub fn scenario_stress(holdings: &[Holding], cash: f64, betas: &HashMap<String, f64>) -> Vec<ScenarioResult> {
    let total: f64 = cash + holdings.iter().map(|h| h.market_value).sum::<f64>();
    if total <= 0.0 || holdings.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (name, start, end, total_ret, days, tail) in crash_windows() {
        let mut bench_path = crash_path(total_ret, days, tail);
        let mut rnd = crate::util::Lcg::new((name.len() as u64) * 7919 + 17);
        for (i, r) in bench_path.iter_mut().enumerate() {
            let wobble = rnd.normal() * 0.004 * if i % 2 == 0 { 1.0 } else { 0.5 };
            *r = (*r + wobble).clamp(-0.105, 0.02);
        }
        let mut covered_mv = 0.0;
        let mut port_rets = vec![0.0; days];
        let mut per_symbol = Vec::new();
        for h in holdings {
            let w = h.market_value / total;
            let beta = betas.get(&h.symbol).copied().unwrap_or(1.0);
            let mut nav = 1.0;
            for (i, br) in bench_path.iter().enumerate() {
                let r = (br * beta).clamp(-0.105, 0.02);
                port_rets[i] += w * r;
                nav *= 1.0 + r;
            }
            per_symbol.push((h.symbol.clone(), (nav - 1.0) * 100.0));
            covered_mv += h.market_value;
        }
        let mut nav: f64 = 1.0;
        let mut peak: f64 = 1.0;
        let mut max_dd: f64 = 0.0;
        for r in &port_rets {
            nav *= 1.0 + r;
            peak = peak.max(nav);
            max_dd = max_dd.min(nav / peak - 1.0);
        }
        let bench_nav: f64 = bench_path.iter().map(|r| 1.0 + r).product();
        out.push(ScenarioResult {
            name: name.to_string(),
            start: start.to_string(),
            end: end.to_string(),
            portfolio_return: (nav - 1.0) * 100.0,
            max_drawdown: max_dd * 100.0,
            worst_day: port_rets.iter().copied().fold(0.0_f64, f64::min) * 100.0,
            benchmark_return: (bench_nav - 1.0) * 100.0,
            coverage: covered_mv / total * 100.0,
            per_symbol,
            source: "参数化压力情景（基于历史窗口的跌幅与节奏假设，非真实历史回放）".into(),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trade(id: &str, date: &str, sym: &str, side: TradeSide, price: f64, qty: f64) -> TradeRecord {
        TradeRecord {
            id: id.into(),
            date: date.into(),
            symbol: sym.into(),
            name: sym.into(),
            side,
            price,
            qty,
            fee: 5.0,
            playbook: String::new(),
            note: String::new(),
        }
    }

    #[test]
    fn replay_excludes_rejected_orders_from_fees() {
        let trades = vec![
            trade("1", "2026-01-02", "600519", TradeSide::Buy, 100.0, 100.0),
            trade("2", "2026-01-03", "600519", TradeSide::Sell, 120.0, 50.0),
            trade("3", "2026-01-04", "600519", TradeSide::Buy, 100.0, 1_000.0),
            trade("4", "2026-01-05", "600519", TradeSide::Sell, 120.0, 1_000.0),
        ];
        let s = replay_trades(&trades, &HashMap::new(), &HashMap::new(), 20_000.0);
        assert_eq!(s.bad_rows.len(), 2);
        assert_eq!(s.total_fees, 10.0);
        assert_eq!(s.cash, 15_990.0);
        assert_eq!(s.holdings[0].qty, 50.0);
    }

    #[test]
    fn replay_handles_buy_sell_and_bad_rows() {
        let trades = vec![
            trade("1", "2026-01-02", "600519", TradeSide::Buy, 100.0, 100.0),
            trade("2", "2026-01-03", "600519", TradeSide::Buy, 120.0, 100.0),
            trade("3", "2026-01-04", "600519", TradeSide::Sell, 130.0, 50.0),
            trade("4", "2026-01-05", "600519", TradeSide::Sell, 130.0, 9999.0),
            trade("5", "2026-01-06", "000001", TradeSide::Buy, 10.0, 100.0),
        ];
        let mut prices = HashMap::new();
        prices.insert("600519".to_string(), 125.0);
        prices.insert("000001".to_string(), 11.0);
        let names = HashMap::new();
        let s = replay_trades(&trades, &prices, &names, 100_000.0);
        assert_eq!(s.bad_rows.len(), 1, "超卖流水应被拒绝");
        let h = s.holdings.iter().find(|h| h.symbol == "600519").unwrap();
        assert!((h.qty - 150.0).abs() < 1e-6);
        assert!(h.avg_cost > 110.0 && h.avg_cost < 110.2);
        assert!(h.pnl > 0.0);
        assert!(s.realized_pnl > 900.0);
        let total_w: f64 = s.holdings.iter().map(|h| h.weight).sum();
        assert!(total_w < 100.0);
        assert!(s.total_asset > 0.0);
    }

    #[test]
    fn analyze_computes_risk_metrics() {
        let holdings = vec![
            Holding { symbol: "A".into(), name: "A".into(), qty: 100.0, avg_cost: 10.0, price: 10.0, market_value: 50_000.0, weight: 50.0, ..Default::default() },
            Holding { symbol: "B".into(), name: "B".into(), qty: 100.0, avg_cost: 10.0, price: 10.0, market_value: 50_000.0, weight: 50.0, ..Default::default() },
        ];
        let mut rets = HashMap::new();
        let mut rnd = crate::util::Lcg::new(7);
        let a: Vec<f64> = (0..120).map(|_| rnd.normal() * 0.015).collect();
        let b: Vec<f64> = (0..120).map(|_| rnd.normal() * 0.01).collect();
        let bench: Vec<f64> = (0..120).map(|_| rnd.normal() * 0.012).collect();
        rets.insert("A".to_string(), a);
        rets.insert("B".to_string(), b);
        let m = analyze(&holdings, 0.0, &rets, &bench, &|s| if s == "A" { "银行".into() } else { "电子".into() });
        assert!((m.hhi - 0.5).abs() < 1e-9);
        assert_eq!(m.top3_weight, 100.0);
        assert!(m.annual_vol > 0.0);
        assert!(m.max_drawdown <= 0.0);
        assert!(m.var95 > 0.0 && m.es95 >= m.var95);
        assert_eq!(m.correlation.len(), 2);
        assert_eq!(m.risk_contributions.len(), 2);
        assert_eq!(m.industry_exposure.len(), 2);
        assert!(m.gaps.is_empty());
    }

    #[test]
    fn risk_contributions_sum_to_100_for_non_degenerate_portfolio() {
        let holdings = vec![
            Holding { symbol: "A".into(), name: "A".into(), qty: 600.0, avg_cost: 100.0, price: 100.0, market_value: 60_000.0, weight: 60.0, ..Default::default() },
            Holding { symbol: "B".into(), name: "B".into(), qty: 400.0, avg_cost: 100.0, price: 100.0, market_value: 40_000.0, weight: 40.0, ..Default::default() },
        ];
        let mut rets = HashMap::new();
        let a: Vec<f64> = (0..60).map(|i| ((i as f64) * 0.17).sin() * 0.02 + 0.001).collect();
        let b: Vec<f64> = (0..60).map(|i| ((i as f64) * 0.11 + 0.7).cos() * 0.01 - 0.0005).collect();
        rets.insert("A".to_string(), a);
        rets.insert("B".to_string(), b);
        let m = analyze(&holdings, 0.0, &rets, &[], &|_| String::new());
        assert_eq!(m.risk_contributions.len(), 2);
        let sum: f64 = m.risk_contributions.iter().map(|(_, v)| v).sum();
        assert!((sum - 100.0).abs() < 1e-6, "risk contribution sum = {sum}");
    }

    #[test]
    fn stress_scenarios_are_bounded() {
        let holdings = vec![Holding { symbol: "A".into(), name: "A".into(), qty: 100.0, avg_cost: 10.0, price: 10.0, market_value: 100_000.0, weight: 100.0, ..Default::default() }];
        let mut betas = HashMap::new();
        betas.insert("A".to_string(), 1.2);
        let res = scenario_stress(&holdings, 0.0, &betas);
        assert_eq!(res.len(), 5);
        for r in &res {
            assert!(r.portfolio_return < 0.0);
            assert!(r.max_drawdown <= 0.0);
            assert!(r.portfolio_return >= -100.0);
            assert!(r.source.contains("非真实历史回放"));
        }
    }
}
