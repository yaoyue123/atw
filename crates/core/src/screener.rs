//! 选股引擎（daily_stock_analysis 体系）：
//! L1 硬过滤 -> 9 因子打分 -> 风险叠加 -> 行业集中度叠加 -> 排名输出。
//! 所有评分公开可复算，不使用黑盒模型。

use crate::domain::*;
use crate::indicators::compute_snapshot;
use crate::util::mean;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug)]
pub struct HardFilterConfig {
    pub exclude_st: bool,
    pub price_min: f64,
    pub price_max: f64,
    pub amount_min: f64,
    pub cap_min: f64,
    pub cap_max: f64,
    pub pe_min: f64,
    pub pe_max: f64,
    pub require_positive_pe: bool,
    pub pb_max: f64,
    pub pb_min: f64,
    pub volume_ratio_min: f64,
    pub volume_ratio_max: f64,
    pub turnover_min: f64,
    pub change_pct_min: f64,
    pub change_pct_max: f64,
    pub change_60d_min: f64,
    pub change_60d_max: f64,
    pub require_ma_bullish: bool,
    pub require_price_above_ma20: bool,
    pub require_macd_positive: bool,
    pub rsi_max: f64,
    pub rsi_min: f64,
    pub require_breakout20: bool,
    pub max_drawdown_from_high: f64,
    pub min_div_yield: f64,
    pub min_roe: f64,
    pub min_profit_yoy: f64,
}

impl Default for HardFilterConfig {
    fn default() -> Self {
        Self {
            exclude_st: true,
            price_min: 2.0,
            price_max: 5000.0,
            amount_min: 30_000_000.0,
            cap_min: 2_000_000_000.0,
            cap_max: 0.0,
            pe_min: 0.0,
            pe_max: 500.0,
            require_positive_pe: true,
            pb_max: 50.0,
            pb_min: 0.0,
            volume_ratio_min: 0.0,
            volume_ratio_max: 0.0,
            turnover_min: 0.0,
            change_pct_min: -10.0,
            change_pct_max: 10.0,
            change_60d_min: -100.0,
            change_60d_max: 500.0,
            require_ma_bullish: false,
            require_price_above_ma20: false,
            require_macd_positive: false,
            rsi_max: 100.0,
            rsi_min: 0.0,
            require_breakout20: false,
            max_drawdown_from_high: 1.0,
            min_div_yield: 0.0,
            min_roe: -100.0,
            min_profit_yoy: -1000.0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ScreenStrategy {
    pub id: &'static str,
    pub name: &'static str,
    pub category: &'static str,
    pub description: &'static str,
    pub filters: HardFilterConfig,
    pub tech_weight: f64,
    pub max_output: usize,
}

fn base() -> HardFilterConfig {
    HardFilterConfig::default()
}

/// 12 个内置选股策略（对齐 daily_stock_analysis 12 YAML 策略）。
pub fn strategies() -> Vec<ScreenStrategy> {
    vec![
        ScreenStrategy {
            id: "balanced_alpha",
            name: "均衡多因子",
            category: "综合",
            description: "价值/流动性/稳定性与动量/活跃度均衡，适合作为默认观察池",
            filters: HardFilterConfig::default(),
            tech_weight: 0.35,
            max_output: 8,
        },
        ScreenStrategy {
            id: "blue_chip_income",
            name: "蓝筹红利",
            category: "红利",
            description: "大市值、正盈利、较高股息与 ROE，追求稳健",
            filters: HardFilterConfig {
                cap_min: 30_000_000_000.0,
                min_div_yield: 1.5,
                min_roe: 8.0,
                require_price_above_ma20: true,
                rsi_max: 75.0,
                ..base()
            },
            tech_weight: 0.2,
            max_output: 8,
        },
        ScreenStrategy {
            id: "capital_heat",
            name: "资金热度",
            category: "热点",
            description: "量比放大、换手活跃、题材热度高，捕捉资金关注方向",
            filters: HardFilterConfig {
                volume_ratio_min: 1.5,
                turnover_min: 3.0,
                max_drawdown_from_high: 0.25,
                ..base()
            },
            tech_weight: 0.6,
            max_output: 8,
        },
        ScreenStrategy {
            id: "dual_low",
            name: "双低策略",
            category: "低估值",
            description: "低 PE + 低 PB，偏好正盈利的中大盘价值股",
            filters: HardFilterConfig {
                pe_max: 20.0,
                pb_max: 2.0,
                cap_min: 5_000_000_000.0,
                ..base()
            },
            tech_weight: 0.15,
            max_output: 8,
        },
        ScreenStrategy {
            id: "low_volatility_quality",
            name: "低波质量",
            category: "质量",
            description: "低波动、高质量（ROE/净利率/稳定性），控制回撤",
            filters: HardFilterConfig {
                min_roe: 8.0,
                cap_min: 10_000_000_000.0,
                rsi_max: 65.0,
                require_price_above_ma20: true,
                ..base()
            },
            tech_weight: 0.25,
            max_output: 8,
        },
        ScreenStrategy {
            id: "momentum_quality",
            name: "动量质量",
            category: "成长",
            description: "盈利增长 + 价格动量 + 多头排列",
            filters: HardFilterConfig {
                min_profit_yoy: 10.0,
                require_ma_bullish: true,
                change_60d_min: 0.0,
                rsi_max: 80.0,
                ..base()
            },
            tech_weight: 0.55,
            max_output: 8,
        },
        ScreenStrategy {
            id: "oversold_reversal",
            name: "超跌反转",
            category: "反转",
            description: "短期跌幅较大、RSI 低位但出现企稳迹象",
            filters: HardFilterConfig {
                change_60d_max: -5.0,
                rsi_max: 45.0,
                change_pct_min: -7.0,
                ..base()
            },
            tech_weight: 0.35,
            max_output: 8,
        },
        ScreenStrategy {
            id: "quality_value",
            name: "质量价值",
            category: "价值",
            description: "高 ROE、正现金流、PE/PB 合理，兼顾质地与估值",
            filters: HardFilterConfig {
                min_roe: 10.0,
                pe_max: 35.0,
                pb_max: 6.0,
                require_positive_pe: true,
                ..base()
            },
            tech_weight: 0.25,
            max_output: 8,
        },
        ScreenStrategy {
            id: "shrink_pullback",
            name: "缩量回踩",
            category: "技术",
            description: "上升趋势中缩量回踩 MA20，量比偏低，等待再次放量",
            filters: HardFilterConfig {
                require_price_above_ma20: true,
                change_60d_min: 0.0,
                volume_ratio_min: 0.4,
                volume_ratio_max: 0.9,
                rsi_max: 65.0,
                max_drawdown_from_high: 0.12,
                ..base()
            },
            tech_weight: 0.5,
            max_output: 8,
        },
        ScreenStrategy {
            id: "volume_breakout",
            name: "放量突破",
            category: "技术",
            description: "突破 20 日高点且明显放量，MACD 红柱配合",
            filters: HardFilterConfig {
                require_breakout20: true,
                volume_ratio_min: 1.8,
                require_macd_positive: true,
                change_pct_min: 1.0,
                ..base()
            },
            tech_weight: 0.65,
            max_output: 8,
        },
        ScreenStrategy {
            id: "us_liquid_momentum",
            name: "海外流动性动量",
            category: "跨市场",
            description: "高流动性 + 动量（美股/港股场景沿用同一评分框架）",
            filters: HardFilterConfig {
                amount_min: 500_000_000.0,
                change_60d_min: 5.0,
                rsi_max: 80.0,
                ..base()
            },
            tech_weight: 0.6,
            max_output: 8,
        },
        ScreenStrategy {
            id: "us_momentum_quality",
            name: "海外动量质量",
            category: "跨市场",
            description: "动量与质量并重（美股/港股场景沿用同一评分框架）",
            filters: HardFilterConfig {
                min_roe: 12.0,
                change_60d_min: 0.0,
                cap_min: 10_000_000_000.0,
                ..base()
            },
            tech_weight: 0.5,
            max_output: 8,
        },
    ]
}

pub fn strategy_by_id(id: &str) -> ScreenStrategy {
    let all = strategies();
    all.iter().find(|s| s.id == id).cloned().unwrap_or_else(|| all[0].clone())
}

/// 快照层硬过滤（仅用全市场实时快照字段，适合先缩小候选集）。
pub fn prefilter_pass(s: &StockSnapshot, f: &HardFilterConfig) -> bool {
    if s.price <= 0.0 {
        return false;
    }
    if f.exclude_st && (s.st || s.name.to_uppercase().contains("ST") || s.name.contains('退')) {
        return false;
    }
    if s.price < f.price_min || s.price > f.price_max {
        return false;
    }
    if f.amount_min > 0.0 && s.amount < f.amount_min {
        return false;
    }
    if s.market_cap < f.cap_min || (f.cap_max > 0.0 && s.market_cap > f.cap_max) {
        return false;
    }
    if f.require_positive_pe && !(s.pe > 0.0) {
        return false;
    }
    if s.pe != 0.0 && (s.pe < f.pe_min || s.pe > f.pe_max) {
        return false;
    }
    if s.pb > 0.0 && (s.pb < f.pb_min || s.pb > f.pb_max) {
        return false;
    }
    if f.volume_ratio_min > 0.0 && s.volume_ratio < f.volume_ratio_min {
        return false;
    }
    if f.volume_ratio_max > 0.0 && s.volume_ratio > f.volume_ratio_max {
        return false;
    }
    if f.turnover_min > 0.0 && s.turnover < f.turnover_min {
        return false;
    }
    if s.change_pct < f.change_pct_min || s.change_pct > f.change_pct_max {
        return false;
    }
    true
}

/// 需要日线派生的硬过滤（真实 K 线计算 MA/RSI/MACD/20日高低/60日涨跌）。
pub fn technical_filter_pass(s: &StockSnapshot, f: &HardFilterConfig) -> bool {
    if s.ma5 <= 0.0 || s.ma20 <= 0.0 {
        return false;
    }
    if (f.change_60d_min > -100.0 || f.change_60d_max < 500.0) && (s.change_60d < f.change_60d_min || s.change_60d > f.change_60d_max) {
        return false;
    }
    if f.require_ma_bullish {
        let ok = s.ma5 >= s.ma10 && s.ma10 >= s.ma20 && s.price >= s.ma5;
        if !ok {
            return false;
        }
    }
    if f.require_price_above_ma20 && !(s.price > s.ma20) {
        return false;
    }
    if f.require_macd_positive && !(s.macd_hist > 0.0) {
        return false;
    }
    if (f.rsi_min > 0.0 || f.rsi_max < 100.0) && !(s.rsi14 > 0.0 && s.rsi14 >= f.rsi_min && s.rsi14 <= f.rsi_max) {
        return false;
    }
    if f.require_breakout20 && !(s.high_20d > 0.0 && s.price >= s.high_20d) {
        return false;
    }
    if f.max_drawdown_from_high < 1.0 && s.high_20d > 0.0 {
        let dd = 1.0 - s.price / s.high_20d;
        if dd > f.max_drawdown_from_high {
            return false;
        }
    }
    true
}

/// 需要真实 F10 基本面的硬过滤。
pub fn fundamental_filter_pass(s: &StockSnapshot, f: &HardFilterConfig) -> bool {
    if f.min_div_yield > 0.0 && s.div_yield < f.min_div_yield {
        return false;
    }
    if f.min_roe > -100.0 && s.roe < f.min_roe {
        return false;
    }
    if f.min_profit_yoy > -1000.0 && s.profit_yoy < f.min_profit_yoy {
        return false;
    }
    true
}

pub fn hard_pass(s: &StockSnapshot, f: &HardFilterConfig) -> bool {
    prefilter_pass(s, f) && technical_filter_pass(s, f) && fundamental_filter_pass(s, f)
}

/// 用真实日线补齐快照的技术字段（全部由真实 K 线计算）。
pub fn enrich_from_bars(s: &mut StockSnapshot, bars: &[Bar]) {
    if bars.len() < 20 {
        return;
    }
    let ind = compute_snapshot(bars);
    let n = bars.len();
    let last = bars[n - 1].close;
    s.ma5 = ind.ma5;
    s.ma10 = ind.ma10;
    s.ma20 = ind.ma20;
    s.ma60 = ind.ma60;
    s.rsi14 = ind.rsi14;
    s.macd_hist = ind.macd_hist;
    if n > 20 && bars[n - 21].close > 0.0 {
        s.change_20d = (last / bars[n - 21].close - 1.0) * 100.0;
    }
    if n > 60 && bars[n - 61].close > 0.0 {
        s.change_60d = (last / bars[n - 61].close - 1.0) * 100.0;
    }
    if n > 5 && bars[n - 6].close > 0.0 {
        s.change_5d = (last / bars[n - 6].close - 1.0) * 100.0;
    }
    // 20 日高低点取前 20 根（不含当日），用于判断突破/回撤位置。
    if n > 20 {
        let prior = &bars[n - 21..n - 1];
        s.high_20d = prior.iter().map(|b| b.high).fold(0.0_f64, f64::max);
        s.low_20d = prior.iter().map(|b| b.low).filter(|x| *x > 0.0).fold(f64::INFINITY, f64::min);
        if !s.low_20d.is_finite() {
            s.low_20d = 0.0;
        }
    }
    if s.volume_ratio <= 0.0 {
        s.volume_ratio = ind.volume_ratio5;
    }
}

/// 用真实 F10 补齐快照的基本面与题材字段。
pub fn enrich_from_f10(s: &mut StockSnapshot, f10: &F10Snapshot) {
    if let Some(f) = &f10.fundamentals {
        s.roe = f.roe;
        s.div_yield = f.div_yield;
        s.sales_yoy = f.sales_yoy;
        s.profit_yoy = f.profit_yoy;
        s.net_margin = f.net_margin;
        s.ps = f.ps;
    }
    if let Some(p) = &f10.profile {
        if s.industry.is_empty() {
            s.industry = p.industry.clone();
        }
        for c in &p.concepts {
            if !s.concepts.contains(c) {
                s.concepts.push(c.clone());
            }
        }
    }
    for t in &f10.core_themes {
        if !s.concepts.contains(&t.name) {
            s.concepts.push(t.name.clone());
        }
    }
}

/// 百分位排名：0..1（越大越好）。
fn pct_rank(values: &[f64], v: f64) -> f64 {
    if values.is_empty() {
        return 0.5;
    }
    let below = values.iter().filter(|x| **x < v && x.is_finite()).count() as f64;
    let valid = values.iter().filter(|x| x.is_finite()).count().max(1) as f64;
    (below + 0.5) / valid
}

fn pct_score(log_series: &[f64], v: f64) -> f64 {
    pct_rank(log_series, if v > 0.0 { v.log10() } else { 0.0 }) * 100.0
}

fn factor_scores(
    s: &StockSnapshot,
    universe: &[StockSnapshot],
    tech_w: f64,
    hot_theme_names: &[String],
) -> (FactorScores, FactorWeights, String) {
    let valid_pe: Vec<f64> = universe.iter().map(|x| x.pe).filter(|p| *p > 0.0 && *p < 500.0).collect();
    let valid_pb: Vec<f64> = universe.iter().map(|x| x.pb).filter(|p| *p > 0.0 && *p < 50.0).collect();
    let log_amt: Vec<f64> = universe.iter().map(|x| if x.amount > 0.0 { x.amount.log10() } else { 0.0 }).collect();
    let log_cap: Vec<f64> = universe.iter().map(|x| if x.market_cap > 0.0 { x.market_cap.log10() } else { 0.0 }).collect();

    let pe_score = if s.pe > 0.0 && s.pe < 500.0 { (1.0 - pct_rank(&valid_pe, s.pe)) * 100.0 } else { 30.0 };
    let pb_score = if s.pb > 0.0 && s.pb < 50.0 { (1.0 - pct_rank(&valid_pb, s.pb)) * 100.0 } else { 30.0 };
    let value = (pe_score * 0.60 + pb_score * 0.40).clamp(0.0, 100.0);

    let liquidity = if s.amount > 0.0 { pct_score(&log_amt, s.amount) } else { 30.0 };

    let mut momentum = 50.0;
    momentum += s.change_pct * 3.0;
    momentum += (s.change_60d * 0.35).clamp(-25.0, 25.0);
    if s.ma5 > 0.0 && s.ma20 > 0.0 && s.ma5 > s.ma20 {
        momentum += 6.0;
    }
    if s.macd_hist > 0.0 {
        momentum += 8.0;
    } else {
        momentum -= 6.0;
    }
    if s.rsi14 > 0.0 {
        momentum += (s.rsi14 - 50.0) * 0.15;
    }
    let momentum = momentum.clamp(0.0, 100.0);

    let mut reversal = 100.0 - (s.change_pct + 3.0).abs() * 10.0;
    if s.rsi14 > 0.0 {
        if s.rsi14 < 30.0 {
            reversal += 10.0;
        }
        if s.rsi14 > 70.0 {
            reversal -= 14.0;
        }
    }
    if s.change_60d < -25.0 {
        reversal -= 8.0;
    }
    if s.change_60d > 50.0 {
        reversal -= 10.0;
    }
    let reversal = reversal.clamp(0.0, 100.0);

    let mut activity = 100.0 - (s.volume_ratio - 2.0).abs() * 16.0 - (s.turnover - 4.0).abs() * 6.0;
    if s.volume_ratio > 5.0 {
        activity -= (s.volume_ratio - 5.0) * 8.0;
    }
    if s.turnover > 12.0 {
        activity -= (s.turnover - 12.0) * 3.0;
    }
    let activity = activity.clamp(0.0, 100.0);

    let mut stability = 78.0;
    stability -= s.change_pct.abs() * 1.5;
    if s.turnover > 8.0 {
        stability -= (s.turnover - 8.0) * 2.0;
    }
    if s.volume_ratio > 4.0 {
        stability -= (s.volume_ratio - 4.0) * 3.0;
    }
    if !(s.pe > 0.0) {
        stability -= 10.0;
    }
    stability -= s.change_60d.abs() * 0.15;
    if s.rsi14 > 0.0 && (s.rsi14 > 80.0 || s.rsi14 < 20.0) {
        stability -= 8.0;
    }
    let stability = stability.clamp(0.0, 100.0);

    let size = if s.market_cap > 0.0 { pct_score(&log_cap, s.market_cap) } else { 40.0 };

    let mut theme_heat = 50.0;
    let mut matched = false;
    for t in hot_theme_names {
        let hit = s.industry.contains(t) || s.concepts.iter().any(|c| c.contains(t) || t.contains(c.as_str()));
        if hit {
            matched = true;
        }
    }
    if !s.industry.is_empty() {
        let peers: Vec<f64> = universe.iter().filter(|x| x.industry == s.industry).map(|x| x.change_pct).collect();
        if peers.len() > 1 {
            theme_heat = (50.0 + mean(&peers) * 10.0).clamp(0.0, 100.0);
        }
    }
    if matched {
        theme_heat = theme_heat.max(75.0);
    }
    let topic_alignment = if hot_theme_names.is_empty() {
        50.0
    } else if matched {
        92.0
    } else {
        38.0
    };

    let fs = FactorScores {
        value,
        liquidity,
        momentum,
        reversal,
        activity,
        stability,
        size,
        theme_heat,
        topic_alignment,
    };
    let w = FactorWeights {
        value: (1.0 - tech_w) * 0.50,
        liquidity: (1.0 - tech_w) * 0.25,
        momentum: tech_w * 0.55,
        reversal: 0.0,
        activity: tech_w * 0.45,
        stability: (1.0 - tech_w) * 0.25,
        size: 0.0,
        theme_heat: 0.0,
        topic_alignment: if tech_w >= 0.6 - 1e-9 { 0.15 } else { 0.0 },
    };
    let thesis = if fs.momentum >= 60.0 && fs.activity >= 55.0 {
        "动量与量能共振，短线关注度较高"
    } else if fs.value >= 60.0 && fs.stability >= 55.0 {
        "估值与稳定性占优，偏中期配置逻辑"
    } else if fs.reversal >= 60.0 {
        "超跌反弹因子占优，注意右侧确认"
    } else {
        "多因子表现均衡，等待催化"
    };
    (fs, w, thesis.to_string())
}

fn risk_overlay(s: &StockSnapshot) -> (f64, Vec<String>) {
    let mut penalty: f64 = 0.0;
    let mut flags = Vec::new();
    if s.change_pct >= 8.0 {
        penalty += 4.0;
        flags.push("追高（涨幅≥8%）".into());
    }
    if s.change_pct <= -7.0 {
        penalty += 3.5;
        flags.push("破位（跌幅≤-7%）".into());
    }
    if s.volume_ratio >= 6.0 {
        penalty += 3.0;
        flags.push("量比过高".into());
    }
    if s.turnover >= 15.0 {
        penalty += 3.0;
        flags.push("换手过高".into());
    }
    if !(s.pe > 0.0) {
        penalty += 3.0;
        flags.push("PE 无效/亏损".into());
    }
    if s.pb >= 8.0 {
        penalty += 2.0;
        flags.push("PB 偏高".into());
    }
    if s.macd_hist < 0.0 {
        penalty += 2.0;
        flags.push("MACD 偏弱".into());
    }
    if s.rsi14 > 75.0 {
        penalty += 1.5;
        flags.push("RSI 超买".into());
    }
    if s.st {
        penalty += 2.0;
        flags.push("ST 风险".into());
    }
    penalty = penalty.min(12.0);
    (penalty, flags)
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ScreenSummary {
    pub strategy_id: String,
    pub strategy_name: String,
    pub evaluated: usize,
    pub passed_hard: usize,
    pub picks: usize,
    pub notes: Vec<String>,
}

/// 执行选股。`hot_themes` 传入当前热门题材名（来自市场情绪/题材模块）。
pub fn run_screen(
    universe: &[StockSnapshot],
    strategy_id: &str,
    hot_themes: &[String],
) -> (Vec<ScreenPick>, ScreenSummary) {
    let strategy = strategy_by_id(strategy_id);
    let passed: Vec<&StockSnapshot> = universe.iter().filter(|s| hard_pass(s, &strategy.filters)).collect();
    let mut summary = ScreenSummary {
        strategy_id: strategy.id.to_string(),
        strategy_name: strategy.name.to_string(),
        evaluated: universe.len(),
        passed_hard: passed.len(),
        picks: 0,
        notes: Vec::new(),
    };
    if passed.is_empty() {
        summary.notes.push("硬过滤后无符合条件的股票，可放宽价格/成交额/PE 条件".into());
        return (Vec::new(), summary);
    }
    let hot: Vec<String> = hot_themes.to_vec();
    let mut scored: Vec<(usize, FactorScores, f64, f64, Vec<String>, String)> = Vec::new();
    for (i, s) in passed.iter().enumerate() {
        let (fs, w, thesis) = factor_scores(s, universe, strategy.tech_weight, &hot);
        let screen_score = fs.weighted(&w).clamp(0.0, 100.0);
        let (penalty, flags) = risk_overlay(s);
        scored.push((i, fs, screen_score, penalty, flags, thesis));
    }
    scored.sort_by(|a, b| {
        let sa = a.2 - a.3;
        let sb = b.2 - b.3;
        sb.partial_cmp(&sa).unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut industry_count: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut picks: Vec<ScreenPick> = Vec::new();
    for (idx, fs, screen_score, penalty, mut flags, thesis) in scored {
        let s = passed[idx];
        let cnt = industry_count.entry(s.industry.clone()).or_insert(0);
        let mut conc_penalty = 0.0;
        if *cnt >= 2 {
            conc_penalty = (3.0 * (*cnt - 1) as f64).min(9.0);
            flags.push(format!(
                "{} 行业集中（第 {} 只）",
                if s.industry.is_empty() { "未知" } else { &s.industry },
                *cnt + 1
            ));
        }
        *cnt += 1;
        let total_penalty = penalty + conc_penalty;
        let final_score = (screen_score - total_penalty).clamp(0.0, 100.0);
        let risk_level = if penalty / 12.0 < 0.33 {
            "低"
        } else if penalty / 12.0 < 0.66 {
            "中"
        } else {
            "高"
        };
        picks.push(ScreenPick {
            rank: 0,
            symbol: s.symbol.clone(),
            name: s.name.clone(),
            price: s.price,
            change_pct: s.change_pct,
            final_score,
            screen_score,
            factor_scores: fs,
            risk_penalty: total_penalty,
            risk_level: risk_level.to_string(),
            risk_flags: flags,
            thesis,
            industry: s.industry.clone(),
            board: s.board,
            pe: s.pe,
            market_cap: s.market_cap,
            ..Default::default()
        });
    }
    picks.sort_by(|a, b| b.final_score.partial_cmp(&a.final_score).unwrap_or(std::cmp::Ordering::Equal));
    picks.truncate(strategy.max_output);
    for (i, p) in picks.iter_mut().enumerate() {
        p.rank = i + 1;
    }
    summary.picks = picks.len();
    summary.notes.push(format!(
        "策略 {}（{}）：评估 {} 只，硬过滤通过 {} 只，输出 {} 只；未使用 LLM 重排",
        strategy.name, strategy.id, summary.evaluated, summary.passed_hard, summary.picks
    ));
    (picks, summary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::demo_snapshot;

    #[test]
    fn all_strategies_run_on_demo_universe() {
        let universe = demo_snapshot();
        for st in strategies() {
            let (picks, sum) = run_screen(&universe, st.id, &["AI算力".into(), "黄金有色".into()]);
            assert_eq!(sum.strategy_id, st.id);
            assert!(picks.len() <= st.max_output);
            for p in &picks {
                assert!(p.final_score >= 0.0 && p.final_score <= 100.0);
                assert!(p.rank >= 1);
            }
        }
    }

    #[test]
    fn all_scores_are_bounded_and_ranked() {
        let universe = demo_snapshot();
        let (picks, _) = run_screen(&universe, "balanced_alpha", &[]);
        assert!(!picks.is_empty());
        for w in picks.windows(2) {
            assert!(w[0].final_score >= w[1].final_score);
        }
    }

    #[test]
    fn enrich_from_bars_handles_exactly_20_bars() {
        let bars = crate::indicators::tests::sample_bars(20);
        let mut s = StockSnapshot::default();
        enrich_from_bars(&mut s, &bars);
        assert!(s.ma5.is_finite() && s.ma5 > 0.0);
        assert!(s.ma10.is_finite() && s.ma20.is_finite());
        assert!(s.rsi14.is_finite());
        assert_eq!(s.high_20d, 0.0);
        assert_eq!(s.low_20d, 0.0);
    }

    #[test]
    fn enrich_from_bars_uses_twenty_prior_bars_for_extremes() {
        let mut bars = crate::indicators::tests::sample_bars(21);
        bars[0].high = 200.0;
        bars[19].low = 80.0;
        bars[20].high = 220.0;
        bars[20].low = 70.0;
        let mut s = StockSnapshot::default();
        enrich_from_bars(&mut s, &bars);
        assert_eq!(s.high_20d, 200.0);
        assert_eq!(s.low_20d, 80.0);
    }
}
