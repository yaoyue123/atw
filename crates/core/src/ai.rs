//! DeepSeek 智能助手：真实数据接地问答、问财自然语言选股、AI 精选重排、复盘/持仓诊断。
//! 所有回答基于实时抓取的真实数据（行情/F10/资金/新闻/研报），缺失字段显式说明。

use crate::agents::data_brief;
use crate::config::Settings;
use crate::domain::*;
use crate::llm::{ChatMessage, LlmConfig};
use std::sync::atomic::AtomicBool;
use crate::providers::service::MarketService;
use crate::screener::{strategy_by_id as screen_strategy, HardFilterConfig, ScreenSummary, strategies};
use crate::signal::Sensitivity;
use crate::storage::LedgerData;
use crate::workflows;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct ChatTurn {
    /// "user" | "assistant"
    pub role: String,
    pub content: String,
    pub time: String,
}

fn ready_llm(settings: &Settings) -> Result<LlmConfig, String> {
    let cfg = settings.llm_with_proxy();
    if cfg.is_ready() {
        Ok(cfg)
    } else {
        Err("DeepSeek 未配置：请在 设置与接口 → DeepSeek 填写 API Key".into())
    }
}

fn detect_symbol(svc: &MarketService, text: &str) -> Option<String> {
    let digits: Vec<&str> = text.split(|c: char| !c.is_ascii_digit()).filter(|s| s.len() == 6).collect();
    if let Some(code) = digits.first() {
        return Some(normalize(code));
    }
    // 全市场真实名称匹配（模糊包含，优先更长名称避免误匹配）。
    if let Ok(list) = svc.universe() {
        let mut best: Option<(usize, String)> = None;
        for s in &list {
            if s.name.chars().count() >= 2 && text.contains(s.name.as_str()) {
                let len = s.name.chars().count();
                if best.as_ref().map(|(l, _)| len > *l).unwrap_or(true) {
                    best = Some((len, s.symbol.clone()));
                }
            }
        }
        if let Some((_, sym)) = best {
            return Some(sym);
        }
    }
    // 东财搜索兜底：取问题中最长的中文/字母数字片段，再尝试问句前 8 个字符。
    let cleaned: String = text.chars().filter(|c| !"？?。，,！!：:；;、 　".contains(*c)).collect();
    let short: String = cleaned.chars().take(8).collect();
    for cand in [cleaned.as_str(), short.as_str()] {
        if cand.is_empty() {
            continue;
        }
        if let Ok(list) = svc.search_stocks(cand) {
            if let Some(q) = list.first() {
                return Some(q.symbol.clone());
            }
        }
    }
    None
}

fn normalize(s: &str) -> String {
    crate::util::normalize_symbol(s)
}

fn market_keyword(text: &str) -> bool {
    ["大盘", "市场", "涨停", "复盘", "情绪", "热点", "板块", "指数", "今天", "今日", "龙虎榜", "题材", "资金"]
        .iter()
        .any(|k| text.contains(k))
}

/// 根据问题抓取真实上下文（个股优先，其次市场总览）。
pub fn build_context(svc: &MarketService, question: &str) -> Result<String, String> {
    if let Some(sym) = detect_symbol(svc, question) {
        let ctx = svc.stock_context(&sym, Sensitivity::Standard)?;
        let mut out = format!("【数据时间】{}\n", crate::util::now_str());
        out.push_str(&data_brief(&ctx));
        out.push_str(&format!(
            "\n【决策仪表盘】{}；建议：{}；失效/风险：{}\n【19路信号】{}\n",
            ctx.dashboard.one_sentence,
            ctx.dashboard.position_advice,
            ctx.dashboard.risk_warnings.join("；"),
            ctx.signal.verdict
        ));
        return Ok(out);
    }
    if market_keyword(question) {
        let mut out = format!("【数据时间】{}\n", crate::util::now_str());
        if let Ok(indices) = svc.indices() {
            let line: Vec<String> = indices.iter().map(|q| format!("{} {:.2} {:+.2}%", q.name, q.price, q.change_pct)).collect();
            out.push_str(&format!("【指数】{}\n", line.join(" | ")));
        }
        if let Ok(pools) = svc.limit_pools() {
            let emo = crate::review::emotion_snapshot(&pools, 0.0, 0, 0);
            out.push_str(&format!(
                "【涨停/情绪】日期 {} 涨停 {} 炸板 {} 跌停 {} 最高连板 {} 昨日涨停溢价 {:.2}% 炸板率 {:.2}%；涨停池：{}\n",
                pools.date,
                pools.limit_up.len(),
                pools.broken.len(),
                pools.limit_down.len(),
                pools.limit_up.iter().map(|s| s.streak).max().unwrap_or(0),
                pools.yesterday_limit_up.iter().map(|s| s.change_pct).sum::<f64>() / pools.yesterday_limit_up.len().max(1) as f64,
                if pools.limit_up.len() + pools.broken.len() > 0 { pools.broken.len() as f64 / (pools.limit_up.len() + pools.broken.len()) as f64 * 100.0 } else { 0.0 },
                pools.limit_up.iter().take(12).map(|s| format!("{}({:.0}板,{})", s.name, s.streak, s.reason)).collect::<Vec<_>>().join("、")
            ));
            let _ = emo;
        }
        if let Ok(themes) = svc.themes() {
            out.push_str(&format!(
                "【热门板块】{}\n",
                themes.iter().take(12).map(|t| format!("{}({:+.2}%,热度{:.0},阶段{})", t.name, t.change_pct, t.heat, t.stage)).collect::<Vec<_>>().join("、")
            ));
        }
        if let Ok(lhb) = svc.lhb(None) {
            out.push_str(&format!(
                "【龙虎榜】{}\n",
                lhb.iter().take(8).map(|l| format!("{} {} 净买入{} {}", l.date, l.name, crate::util::money(l.net_buy), l.reason)).collect::<Vec<_>>().join("；")
            ));
        }
        if let Ok(news) = svc.fast_news() {
            out.push_str("【7x24快讯】\n");
            for n in news.iter().take(8) {
                out.push_str(&format!("- [{}] {}\n", n.time, n.title));
            }
        }
        return Ok(out);
    }
    // 一般问题也尽量附带市场概览（失败的接口静默省略）。
    let mut out = format!("【数据时间】{}\n", crate::util::now_str());
    if let Ok(indices) = svc.indices() {
        out.push_str(&format!("【指数】{}\n", indices.iter().take(4).map(|q| format!("{} {:+.2}%", q.name, q.change_pct)).collect::<Vec<_>>().join(" | ")));
    }
    if let Ok(themes) = svc.themes() {
        out.push_str(&format!("【热门板块】{}\n", themes.iter().take(8).map(|t| format!("{}({:+.2}%)", t.name, t.change_pct)).collect::<Vec<_>>().join("、")));
    }
    Ok(out)
}

/// 流式 AI 问答（与 [`chat`] 相同的真实数据接地与规则，额外逐段回调输出文本）。
pub fn chat_stream(
    svc: &MarketService,
    settings: &Settings,
    history: &[ChatTurn],
    on_delta: &mut dyn FnMut(&str),
    cancel: &AtomicBool,
) -> Result<String, String> {
    let cfg = ready_llm(settings)?;
    let last_user = history.iter().rev().find(|m| m.role == "user").map(|m| m.content.clone()).ok_or_else(|| "缺少用户问题".to_string())?;
    let context = build_context(svc, &last_user).unwrap_or_else(|e| format!("（实时数据获取失败：{e}）"));
    let system = format!(
        "你是 Vernier（微尔）的 A 股智能投研助手。回答规则：1) 只能基于给定真实数据与事实，禁止编造数字、价格或事件；2) 数据缺失时明确写“数据缺失”；3) 标注数据时间与来源；4) 结论要给出关键观察位、风险与失效条件；5) 不构成投资建议，不承诺收益；6) 用中文回答，条理清晰，先结论后要点。\n\n实时上下文：\n{context}"
    );
    let mut msgs = vec![ChatMessage { role: "system".into(), content: system }];
    for m in history.iter().rev().take(8).collect::<Vec<_>>().into_iter().rev() {
        if m.role == "user" || m.role == "assistant" {
            if m.role == "assistant" && m.content.trim().is_empty() {
                continue;
            }
            msgs.push(ChatMessage { role: m.role.clone(), content: m.content.clone() });
        }
    }
    cfg.chat_stream(&msgs, on_delta, cancel)
}

/// AI 问答（自动接地真实个股/市场数据）。
pub fn chat(svc: &MarketService, settings: &Settings, history: &[ChatTurn]) -> Result<String, String> {
    let cfg = ready_llm(settings)?;
    let last_user = history.iter().rev().find(|m| m.role == "user").map(|m| m.content.clone()).ok_or_else(|| "缺少用户问题".to_string())?;
    let context = build_context(svc, &last_user).unwrap_or_else(|e| format!("（实时数据获取失败：{e}）"));
    let system = format!(
        "你是 Vernier（微尔）的 A 股智能投研助手。回答规则：1) 只能基于给定真实数据与事实，禁止编造数字、价格或事件；2) 数据缺失时明确写“数据缺失”；3) 标注数据时间与来源；4) 结论要给出关键观察位、风险与失效条件；5) 不构成投资建议，不承诺收益；6) 用中文回答，条理清晰，先结论后要点。\n\n实时上下文：\n{context}"
    );
    let mut msgs = vec![ChatMessage { role: "system".into(), content: system }];
    for m in history.iter().rev().take(8).collect::<Vec<_>>().into_iter().rev() {
        if m.role == "user" || m.role == "assistant" {
            msgs.push(ChatMessage { role: m.role.clone(), content: m.content.clone() });
        }
    }
    cfg.chat(&msgs)
}

// ---------------------------------------------------------------- 问财 / NL 选股
fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct NlScreenPlan {
    #[serde(default)]
    pub strategy_id: Option<String>,
    #[serde(default)]
    pub min_price: Option<f64>,
    #[serde(default)]
    pub max_price: Option<f64>,
    #[serde(default)]
    pub min_pe: Option<f64>,
    #[serde(default)]
    pub max_pe: Option<f64>,
    #[serde(default)]
    pub min_pb: Option<f64>,
    #[serde(default)]
    pub max_pb: Option<f64>,
    #[serde(default)]
    pub min_market_cap_yi: Option<f64>,
    #[serde(default)]
    pub max_market_cap_yi: Option<f64>,
    #[serde(default)]
    pub min_amount_yi: Option<f64>,
    #[serde(default)]
    pub min_turnover: Option<f64>,
    #[serde(default)]
    pub min_volume_ratio: Option<f64>,
    #[serde(default)]
    pub min_change_pct: Option<f64>,
    #[serde(default)]
    pub max_change_pct: Option<f64>,
    #[serde(default)]
    pub min_roe: Option<f64>,
    #[serde(default)]
    pub min_div_yield: Option<f64>,
    #[serde(default)]
    pub min_profit_yoy: Option<f64>,
    #[serde(default)]
    pub max_output: Option<usize>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub keywords: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub explanation: String,
}

/// 用 DeepSeek 把自然语言选股需求解析为结构化条件。
pub fn parse_nl_screen(settings: &Settings, query: &str) -> Result<NlScreenPlan, String> {
    let cfg = ready_llm(settings)?;
    let catalog: String = strategies()
        .iter()
        .map(|s| format!("- {}：{}（{}）：{}", s.id, s.name, s.category, s.description))
        .collect::<Vec<_>>()
        .join("\n");
    let system = "你是 Vernier（微尔）的自然语言选股解析器。将用户自然语言转化为严格 JSON 选股条件，只输出 JSON 对象，不要解释。可用字段：strategy_id（从策略目录选一个最匹配的，或 null）、min_price、max_price、min_pe、max_pe、min_pb、max_pb、min_market_cap_yi（总市值亿元）、max_market_cap_yi、min_amount_yi（成交额亿元）、min_turnover（换手率%）、min_volume_ratio、min_change_pct、max_change_pct、min_roe（%）、min_div_yield（%）、min_profit_yoy（%）、max_output（1-20，默认 8）、keywords（行业/概念/名称关键词数组，如[\"半导体\"]）、explanation（中文复述条件）。未提及的字段填 null 或省略；不能编造用户没提的数值。";
    let user = format!("策略目录：\n{catalog}\n\n用户需求：{query}\n请输出 JSON。");
    cfg.complete_json::<NlScreenPlan>(system, &user)
}

fn plan_to_filters(plan: &NlScreenPlan) -> (HardFilterConfig, Vec<String>, usize) {
    let mut f = if let Some(id) = &plan.strategy_id {
        screen_strategy(id).filters
    } else {
        HardFilterConfig::default()
    };
    if let Some(v) = plan.min_price.filter(|v| *v > 0.0) {
        f.price_min = v;
    }
    if let Some(v) = plan.max_price.filter(|v| *v > 0.0) {
        f.price_max = v;
    }
    if let Some(v) = plan.min_pe.filter(|v| *v >= 0.0) {
        f.pe_min = v;
    }
    if let Some(v) = plan.max_pe.filter(|v| *v > 0.0) {
        f.pe_max = v;
    }
    if let Some(v) = plan.min_pb.filter(|v| *v >= 0.0) {
        f.pb_min = v;
    }
    if let Some(v) = plan.max_pb.filter(|v| *v > 0.0) {
        f.pb_max = v;
    }
    if let Some(v) = plan.min_market_cap_yi.filter(|v| *v > 0.0) {
        f.cap_min = v * 1e8;
    }
    if let Some(v) = plan.max_market_cap_yi.filter(|v| *v > 0.0) {
        f.cap_max = v * 1e8;
    }
    if let Some(v) = plan.min_amount_yi.filter(|v| *v > 0.0) {
        f.amount_min = v * 1e8;
    }
    if let Some(v) = plan.min_turnover.filter(|v| *v > 0.0) {
        f.turnover_min = v;
    }
    if let Some(v) = plan.min_volume_ratio.filter(|v| *v > 0.0) {
        f.volume_ratio_min = v;
    }
    if let Some(v) = plan.min_change_pct {
        f.change_pct_min = v;
    }
    if let Some(v) = plan.max_change_pct {
        f.change_pct_max = v;
    }
    if let Some(v) = plan.min_roe {
        f.min_roe = v;
    }
    if let Some(v) = plan.min_div_yield.filter(|v| *v > 0.0) {
        f.min_div_yield = v;
    }
    if let Some(v) = plan.min_profit_yoy {
        f.min_profit_yoy = v;
    }
    let max_output = plan.max_output.unwrap_or(8).clamp(1, 20);
    (f, plan.keywords.clone(), max_output)
}

/// 问财选股：自然语言 → 真实条件 → 真实数据筛选（可选 AI 精选重排）。
pub fn nl_screen(
    svc: &MarketService,
    settings: &Settings,
    query: &str,
    use_ai_rerank: bool,
) -> Result<(NlScreenPlan, Vec<ScreenPick>, ScreenSummary), String> {
    let plan = parse_nl_screen(settings, query)?;
    let (filters, keywords, max_output) = plan_to_filters(&plan);
    let label = if plan.explanation.trim().is_empty() { query.to_string() } else { plan.explanation.clone() };
    let (picks, mut summary) = workflows::screen_custom_live(svc, filters, keywords, max_output, &label)?;
    let mut picks = picks;
    if use_ai_rerank && !picks.is_empty() {
        let cfg = ready_llm(settings)?;
        let (rp, note) = rerank_picks(svc, &cfg, picks)?;
        picks = rp;
        summary.notes.push(note);
    }
    Ok((plan, picks, summary))
}

// ---------------------------------------------------------------- AI 精选重排
#[derive(Debug, Deserialize)]
struct RerankOut {
    #[serde(default)]
    items: Vec<RerankItem>,
}

#[derive(Debug, Deserialize)]
struct RerankItem {
    symbol: String,
    #[serde(default)]
    score: f64,
    #[serde(default)]
    thesis: String,
    #[serde(default, alias = "risk", alias = "risks")]
    risks: Vec<String>,
}

/// 对候选池调用 DeepSeek 逐只打分（0-100）并给出点评，按 DSA w_llm=0.4 重排。
pub fn rerank_picks(svc: &MarketService, cfg: &LlmConfig, mut picks: Vec<ScreenPick>) -> Result<(Vec<ScreenPick>, String), String> {
    if picks.is_empty() {
        return Ok((picks, "AI 重排跳过：候选为空".into()));
    }
    let top_n = picks.len().min(15);
    let mut rows = Vec::new();
    for p in picks.iter().take(top_n) {
        let mut line = format!(
            "{} {} 现价{:.2} 涨跌{:+.2}% 行业{} 规则分{:.1} 因子(价值{:.0}/动量{:.0}/稳定{:.0}/活跃{:.0}/反转{:.0}) 风险:{}",
            p.symbol, p.name, p.price, p.change_pct, p.industry, p.screen_score, p.factor_scores.value, p.factor_scores.momentum, p.factor_scores.stability, p.factor_scores.activity, p.factor_scores.reversal, p.risk_flags.join("/")
        );
        if let Ok(q) = svc.quote(&p.symbol) {
            line.push_str(&format!(" | 实时价{:.2} 涨跌{:+.2}% 量比{:.2} 换手{:.2}% 市值{} PE{:.2} PB{:.2} 行业{}", q.price, q.change_pct, q.volume_ratio, q.turnover, crate::util::money(q.market_cap), q.pe, q.pb, q.industry));
        }
        rows.push(line);
    }
    let system = "你是A股量化+基本面选股评审。只依据给定真实数据对候选股票打分（0-100）并给出不超过60字的中文点评（突出关键逻辑与主要风险），不得编造数据。输出严格 JSON：{\"items\":[{\"symbol\":\"代码\",\"score\":0-100,\"thesis\":\"点评\",\"risks\":[\"风险1\"]}]}，必须覆盖全部给定代码。";
    let user = format!("候选（真实行情与多因子评分）：\n{}\n请输出 JSON。", rows.join("\n"));
    let out = cfg.complete_json::<RerankOut>(system, &user)?;
    let mut map: std::collections::HashMap<String, RerankItem> = out.items.into_iter().map(|i| (i.symbol.clone(), i)).collect();
    let mut scored = 0usize;
    for p in picks.iter_mut() {
        if let Some(item) = map.remove(&p.symbol) {
            let s = item.score.clamp(0.0, 100.0);
            p.llm_score = s;
            p.llm_thesis = item.thesis;
            p.llm_risks = item.risks;
            p.final_score = (p.screen_score * 0.6 + s * 0.4 - p.risk_penalty).clamp(0.0, 100.0);
            scored += 1;
        } else {
            p.final_score = (p.screen_score - p.risk_penalty).clamp(0.0, 100.0);
        }
    }
    picks.sort_by(|a, b| b.final_score.partial_cmp(&a.final_score).unwrap_or(std::cmp::Ordering::Equal));
    for (i, p) in picks.iter_mut().enumerate() {
        p.rank = i + 1;
    }
    let note = format!("AI 精选：DeepSeek 对前 {} 只候选打分（成功 {}/{}），final = screen_score×0.6 + llm_score×0.4 − 风险惩罚", top_n, scored, top_n);
    Ok((picks, note))
}

// ---------------------------------------------------------------- 诊断点评
fn llm_brief(cfg: &LlmConfig, system: &str, user: &str) -> Result<String, String> {
    let out = cfg.complete(system, user)?;
    if out.trim().is_empty() {
        Err("DeepSeek 返回为空".into())
    } else {
        Ok(out.trim().to_string())
    }
}

/// 个股 AI 点评（基于真实 F10/行情/资金/新闻）。
pub fn stock_comment(svc: &MarketService, settings: &Settings, symbol: &str) -> Result<String, String> {
    let cfg = ready_llm(settings)?;
    let ctx = svc.stock_context(symbol, Sensitivity::Standard)?;
    let brief = data_brief(&ctx);
    llm_brief(
        &cfg,
        "你是严谨的A股研究员。只依据给定真实数据撰写 200-300 字个股点评：核心结论、技术位、基本面与资金、关键风险/失效条件、需补充验证的数据；不得编造数字或承诺收益，中文回答。",
        &format!("真实数据：\n{brief}\n\n仪表盘：{}\n信号：{}", ctx.dashboard.one_sentence, ctx.signal.verdict),
    )
}

/// 短线复盘 AI 点评（真实涨停池/板块/龙虎榜/快讯）。
pub fn review_comment(svc: &MarketService, settings: &Settings) -> Result<String, String> {
    let cfg = ready_llm(settings)?;
    let snap = workflows::review_live(svc)?;
    let ladder: String = snap.ladder.iter().take(5).map(|(h, list)| format!("{}板：{}", h, list.iter().take(8).map(|s| format!("{}({})", s.name, s.reason.chars().take(16).collect::<String>())).collect::<Vec<_>>().join("、"))).collect::<Vec<_>>().join("；");
    let themes: String = snap.themes.iter().take(10).map(|t| format!("{}({:+.2}%,{})", t.name, t.change_pct, t.stage)).collect::<Vec<_>>().join("、");
    let lhb: String = snap.lhb.iter().take(8).map(|l| format!("{} {} 净买入{} {}", l.date, l.name, crate::util::money(l.net_buy), l.reason)).collect::<Vec<_>>().join("；");
    let news: String = snap.news.iter().take(10).map(|n| format!("[{}] {}", n.time, n.title)).collect::<Vec<_>>().join("；");
    let user = format!(
        "复盘日期 {}。情绪分 {:.1}（{}）：涨停 {} 炸板 {} 跌停 {}，最高连板 {}，晋级率 {:.1}%，昨日涨停溢价 {:+.2}%，炸板率 {:.1}%，上涨 {} / 下跌 {}。\n连板梯队：{}\n热门板块：{}\n龙虎榜：{}\n快讯：{}",
        snap.date, snap.emotion.score, snap.emotion.phase, snap.emotion.limit_up, snap.emotion.broken, snap.emotion.limit_down, snap.emotion.max_streak, snap.emotion.promotion_rate, snap.emotion.yesterday_premium, snap.emotion.broken_rate, snap.emotion.up_count, snap.emotion.down_count, ladder, themes, lhb, news
    );
    llm_brief(&cfg, "你是A股短线复盘研究员。基于真实盘面数据输出 250-350 字复盘：情绪周期阶段、主线与分歧、资金与龙虎榜信号、明日观察条件与风险；只引用给定数字，不编造，不承诺收益，中文回答。", &user)
}

fn portfolio_user_prompt(check: &workflows::PortfolioCheck) -> String {
    let holdings: String = check.ledger.holdings.iter().map(|h| format!("{} {} 数量{:.0} 成本{:.2} 现价{:.2} 盈亏{:+.2}% 权重{:.1}%", h.symbol, h.name, h.qty, h.avg_cost, h.price, h.pnl_pct, h.weight)).collect::<Vec<_>>().join("；");
    let m = &check.metrics;
    format!(
        "总资产 {:.2} 可用现金 {:.2} 累计收益 {:.2}% 年化波动 {:.2}% 最大回撤 {:.2}% VaR95 {:.2}% 集中度HHI {:.3} 行业暴露：{:?}。\n持仓：{}\n压力情景：{}\n数据缺口：{}",
        check.ledger.total_asset, check.ledger.cash, m.total_return * 100.0, m.annual_vol * 100.0, m.max_drawdown * 100.0, m.var95 * 100.0, m.hhi, m.industry_exposure, if holdings.is_empty() { "空仓".into() } else { holdings }, check.scenarios.iter().map(|s| format!("{} 组合收益 {:.2}% 回撤 {:.2}%", s.name, s.portfolio_return, s.max_drawdown)).collect::<Vec<_>>().join("；"), m.gaps.join("；")
    )
}

/// 持仓 AI 诊断（真实行情/F10/风险指标）。
pub fn portfolio_comment(svc: &MarketService, settings: &Settings, ledger: &LedgerData) -> Result<String, String> {
    let cfg = ready_llm(settings)?;
    let check = workflows::portfolio_live(svc, ledger)?;
    let user = portfolio_user_prompt(&check);
    llm_brief(&cfg, "你是A股组合风控顾问。基于真实持仓与风险指标给出 250-350 字诊断：集中度/回撤/流动性风险、情景压力结论、调整建议与触发条件；只能引用给定数字，不编造，不承诺收益，中文回答。", &user)
}

/// 设置页“测试连接”。
pub fn test_llm(settings: &Settings) -> Result<String, String> {
    let cfg = settings.llm_with_proxy();
    cfg.test_connection()
}

/// 获取可选策略列表（供问财提示）。
pub fn strategy_prompt_catalog() -> Vec<(String, String, String)> {
    strategies().iter().map(|s| (s.id.to_string(), s.name.to_string(), s.category.to_string())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::ScenarioResult;

    #[test]
    fn portfolio_prompt_scales_only_fractional_metrics() {
        let mut check = workflows::PortfolioCheck::default();
        check.metrics.total_return = 0.125;
        check.metrics.max_drawdown = -0.15;
        check.scenarios.push(ScenarioResult {
            name: "压力测试".into(),
            portfolio_return: -12.5,
            max_drawdown: -18.25,
            ..Default::default()
        });
        let prompt = portfolio_user_prompt(&check);
        assert!(prompt.contains("累计收益 12.50%"), "{prompt}");
        assert!(prompt.contains("最大回撤 -15.00%"), "{prompt}");
        assert!(prompt.contains("压力测试 组合收益 -12.50% 回撤 -18.25%"), "{prompt}");
    }

    #[test]
    fn nl_screen_plan_accepts_missing_null_and_values() {
        let missing: NlScreenPlan = serde_json::from_str("{}").unwrap();
        assert!(missing.keywords.is_empty());
        assert_eq!(missing.explanation, "");
        let nulls: NlScreenPlan =
            serde_json::from_str(r#"{"keywords":null,"explanation":null}"#).unwrap();
        assert!(nulls.keywords.is_empty());
        assert_eq!(nulls.explanation, "");
        let full: NlScreenPlan = serde_json::from_str(
            r#"{"keywords":["半导体","AI"],"explanation":"市盈率低于20"}"#,
        )
        .unwrap();
        assert_eq!(full.keywords, vec!["半导体", "AI"]);
        assert_eq!(full.explanation, "市盈率低于20");
    }

    #[test]
    fn nl_screen_plan_rejects_wrong_field_types() {
        assert!(serde_json::from_str::<NlScreenPlan>(r#"{"keywords":"半导体"}"#).is_err());
        assert!(serde_json::from_str::<NlScreenPlan>(r#"{"keywords":[123]}"#).is_err());
        assert!(serde_json::from_str::<NlScreenPlan>(r#"{"explanation":123}"#).is_err());
        assert!(serde_json::from_str::<NlScreenPlan>(r#"{"min_price":"10"}"#).is_err());
    }
}
