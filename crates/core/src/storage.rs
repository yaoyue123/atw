//! 本地持久化：JSON 文件（原子写入），零数据库依赖，便携友好。
//!
//! 存储结构：
//! - settings.json        主题/自选/LLM/数据模式/端口
//! - ledger.json          交易流水与初始资金
//! - journal.json         交易日志 + 明日验证
//! - decisions.json       多智能体决策记录（绩效跟踪）
//! - research/*.json      深度研究报告归档
//! - reports/*.md         深度研究报告 Markdown
//! - local-api.json       本地 API/MCP 端口与令牌

use crate::config::Settings;
use crate::domain::{AgentAnalysis, DecisionRecord, JournalEntry, ResearchReport, TradeRecord, TradeSide, VerificationItem};
use crate::util::{now_ts, Lcg};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct LedgerData {
    pub initial_cash: f64,
    pub trades: Vec<TradeRecord>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct JournalData {
    pub entries: Vec<JournalEntry>,
    pub verifications: Vec<VerificationItem>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct LocalApiInfo {
    pub port: u16,
    pub token: String,
    pub read_only: bool,
    pub started_at: String,
}

pub struct Store {
    root: PathBuf,
}

impl Store {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        let _ = fs::create_dir_all(&root);
        let _ = fs::create_dir_all(root.join("research"));
        let _ = fs::create_dir_all(root.join("reports"));
        Self { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn read<T: DeserializeOwned + Default>(&self, name: &str) -> T {
        match fs::read_to_string(self.path(name)) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_default(),
            Err(_) => T::default(),
        }
    }

    fn write<T: Serialize + ?Sized>(&self, name: &str, value: &T) {
        let path = self.path(name);
        let tmp = path.with_extension("json.tmp");
        if let Ok(text) = serde_json::to_string_pretty(value) {
            if fs::write(&tmp, text).is_ok() && fs::rename(&tmp, &path).is_err() {
                let _ = fs::remove_file(&path);
                let _ = fs::rename(&tmp, &path);
            }
        }
    }

    pub fn settings(&self) -> Settings {
        let mut s: Settings = self.read("settings.json");
        if s.watchlist.is_empty() {
            s.watchlist = Settings::default().watchlist;
        }
        if s.theme.is_empty() {
            s.theme = "dark".into();
        }
        if s.api_port == 0 {
            s.api_port = 32170;
        }
        if s.llm.model.is_empty() {
            s.llm = crate::llm::LlmConfig::default();
        }
        s
    }

    pub fn save_settings(&self, settings: &Settings) {
        self.write("settings.json", settings);
    }

    pub fn ledger(&self, default_cash: f64) -> LedgerData {
        let mut l: LedgerData = self.read("ledger.json");
        if l.initial_cash <= 0.0 {
            l.initial_cash = if default_cash > 0.0 { default_cash } else { 100_000.0 };
        }
        l
    }

    pub fn save_ledger(&self, ledger: &LedgerData) {
        self.write("ledger.json", ledger);
    }

    pub fn journal(&self) -> JournalData {
        self.read("journal.json")
    }

    pub fn save_journal(&self, data: &JournalData) {
        self.write("journal.json", data);
    }

    pub fn decisions(&self) -> Vec<DecisionRecord> {
        self.read("decisions.json")
    }

    pub fn save_decisions(&self, list: &[DecisionRecord]) {
        self.write("decisions.json", list);
    }

    pub fn save_research(&self, report: &ResearchReport) -> PathBuf {
        let safe = format!("{}_{}", report.symbol, chrono::Local::now().format("%Y%m%d_%H%M%S"));
        let json_path = self.root.join("research").join(format!("{safe}.json"));
        let _ = fs::write(&json_path, serde_json::to_string_pretty(report).unwrap_or_default());
        let md_path = self.root.join("reports").join(format!("{safe}.md"));
        let _ = fs::write(&md_path, &report.report_md);
        md_path
    }

    pub fn list_research(&self) -> Vec<ResearchReport> {
        let mut out = Vec::new();
        if let Ok(rd) = fs::read_dir(self.root.join("research")) {
            for entry in rd.flatten() {
                if entry.path().extension().map(|e| e == "json").unwrap_or(false) {
                    if let Ok(text) = fs::read_to_string(entry.path()) {
                        if let Ok(r) = serde_json::from_str::<ResearchReport>(&text) {
                            out.push(r);
                        }
                    }
                }
            }
        }
        out.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        out
    }

    pub fn save_agents(&self, analysis: &AgentAnalysis) {
        let mut list = self.list_agents();
        list.retain(|a| !(a.symbol == analysis.symbol && a.generated_at == analysis.generated_at));
        list.insert(0, analysis.clone());
        list.truncate(50);
        self.write("agents.json", &list);
    }

    pub fn list_agents(&self) -> Vec<AgentAnalysis> {
        self.read("agents.json")
    }

    pub fn chat(&self) -> Vec<crate::ai::ChatTurn> {
        self.read("chat.json")
    }

    pub fn save_chat(&self, messages: &[crate::ai::ChatTurn]) {
        self.write("chat.json", messages);
    }

    pub fn alerts(&self) -> Vec<crate::alert::AlertRule> {
        self.read("alerts.json")
    }

    pub fn save_alerts(&self, rules: &[crate::alert::AlertRule]) {
        self.write("alerts.json", rules);
    }

    pub fn alert_events(&self) -> Vec<crate::alert::AlertEvent> {
        self.read("alert_events.json")
    }

    pub fn save_alert_events(&self, events: &[crate::alert::AlertEvent]) {
        self.write("alert_events.json", events);
    }

    pub fn local_api_info(&self) -> Option<LocalApiInfo> {
        let text = fs::read_to_string(self.path("local-api.json")).ok()?;
        serde_json::from_str(&text).ok()
    }

    pub fn save_local_api_info(&self, info: &LocalApiInfo) {
        self.write("local-api.json", info);
    }

    /// 本地 RAG 知识库（独立 SQLite `data/kb.db`）。
    pub fn kb(&self) -> Result<crate::kb::KnowledgeBase, String> {
        crate::kb::KnowledgeBase::open(self.root.join("kb.db"))
    }

    pub fn schedules(&self) -> Vec<crate::schedule::ScheduledTask> {
        let tasks: Vec<crate::schedule::ScheduledTask> = self.read("schedules.json");
        crate::schedule::normalize_tasks(tasks)
    }

    pub fn save_schedules(&self, tasks: &[crate::schedule::ScheduledTask]) {
        self.write("schedules.json", tasks);
    }

    /// 因子研发实验记录（最近 40 条，最新在前）。
    pub fn factor_experiments(&self) -> Vec<crate::factor_eval::FactorResearchReport> {
        self.read("factor_experiments.json")
    }

    pub fn save_factor_experiment(&self, report: &crate::factor_eval::FactorResearchReport) {
        let mut list = self.factor_experiments();
        list.retain(|r| !(r.dataset == report.dataset && r.horizon == report.horizon && r.split_date == report.split_date && r.selected.len() == report.selected.len() && r.selected.iter().zip(&report.selected).all(|(a, b)| a.name == b.name && (a.train_rank_ic - b.train_rank_ic).abs() < 1e-12)));
        list.insert(0, report.clone());
        list.truncate(40);
        self.write("factor_experiments.json", &list);
    }

    /// 生成并持久化本地 API 令牌（首次启动时，类似 go-stock 的 local-api.json）。
    pub fn ensure_api_token(&self) -> (u16, String) {
        let settings = self.settings();
        if let Some(info) = self.local_api_info() {
            if info.port == settings.api_port && !info.token.is_empty() {
                return (info.port, info.token);
            }
        }
        let mut seed = (now_ts() as u64) ^ ((std::process::id() as u64) << 32);
        let mut rnd = Lcg::new(seed.max(1));
        let alphabet = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";
        let mut token = String::new();
        for _ in 0..32 {
            seed = rnd.next_u64();
            token.push(alphabet[(seed % alphabet.len() as u64) as usize] as char);
        }
        let info = LocalApiInfo {
            port: settings.api_port,
            token: token.clone(),
            read_only: true,
            started_at: crate::util::now_str(),
        };
        self.save_local_api_info(&info);
        (info.port, token)
    }
}

/// 从文件读取并解析交易流水 CSV，自动兼容 UTF-8 与 GB18030/GBK（同花顺导出常见）。
pub fn import_trades_file(path: &str) -> Result<Vec<TradeRecord>, String> {
    let p = path.trim().trim_matches('"');
    if p.is_empty() {
        return Err("请填写 CSV 文件路径".into());
    }
    let bytes = fs::read(p).map_err(|e| format!("读取 CSV 失败：{e}"))?;
    let text = match std::str::from_utf8(&bytes) {
        Ok(s) => s.to_string(),
        Err(_) => {
            let (decoded, _, _) = encoding_rs::GB18030.decode(&bytes);
            decoded.into_owned()
        }
    };
    import_trades_csv(&text)
}

/// 解析券商/同花顺导出的成交 CSV（或制表符分隔文本）为交易流水。
/// 支持中文/英文表头，自动识别日期、代码、名称、方向、价格、数量、费用列。
pub fn import_trades_csv(text: &str) -> Result<Vec<TradeRecord>, String> {
    fn split_line(line: &str, delim: char) -> Vec<String> {
        let mut out = Vec::new();
        let mut cur = String::new();
        let mut quoted = false;
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '"' {
                if quoted && chars.peek() == Some(&'"') {
                    cur.push('"');
                    chars.next();
                } else {
                    quoted = !quoted;
                }
            } else if c == delim && !quoted {
                out.push(cur.trim().trim_matches('"').to_string());
                cur.clear();
            } else {
                cur.push(c);
            }
        }
        out.push(cur.trim().trim_matches('"').to_string());
        out
    }
    fn clean_num(s: &str) -> f64 {
        s.chars().filter(|c| c.is_ascii_digit() || matches!(c, '.' | '-')).collect::<String>().parse().unwrap_or(0.0)
    }
    fn norm_date(s: &str) -> Option<String> {
        let t = s.trim();
        let digits: String = t.chars().filter(|c| c.is_ascii_digit()).collect();
        if t.len() >= 10 && t.as_bytes()[4] == b'-' && t.as_bytes()[7] == b'-' {
            let Some(head) = t.get(..10) else { return None };
            return Some(head.to_string());
        }
        if t.len() >= 10 && t.as_bytes()[4] == b'/' && t.as_bytes()[7] == b'/' {
            let Some(head) = t.get(..10) else { return None };
            return Some(head.replace('/', "-"));
        }
        if digits.len() >= 8 {
            let d = &digits[..8];
            return Some(format!("{}-{}-{}", &d[0..4], &d[4..6], &d[6..8]));
        }
        None
    }
    let lines: Vec<&str> = text.lines().map(|l| l.trim().trim_start_matches('\u{feff}')).filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
    if lines.is_empty() {
        return Err("CSV 文件为空".into());
    }
    let header_idx = lines
        .iter()
        .position(|l| {
            let low = l.to_lowercase();
            (low.contains("代码") || low.contains("code")) && (low.contains("日期") || low.contains("date") || low.contains("时间"))
        })
        .ok_or_else(|| "未找到表头（需包含日期与证券代码列）".to_string())?;
    let header_line = lines[header_idx];
    let delim = if header_line.matches('\t').count() >= 2 {
        '\t'
    } else if header_line.matches(';').count() > header_line.matches(',').count() {
        ';'
    } else {
        ','
    };
    let headers: Vec<String> = split_line(header_line, delim).into_iter().map(|h| h.to_lowercase()).collect();
    let find_col = |keys: &[&str]| -> Option<usize> { headers.iter().position(|h| keys.iter().any(|k| h.contains(k))) };
    let date_col = find_col(&["成交日期", "日期", "成交时间", "date", "time"]);
    let code_col = find_col(&["证券代码", "股票代码", "代码", "code", "symbol"]);
    let name_col = find_col(&["证券名称", "股票名称", "名称", "name"]);
    let side_col = find_col(&["买卖标志", "买卖方向", "操作", "方向", "委托方向", "side", "买卖", "bs"]);
    let price_col = find_col(&["成交价格", "成交均价", "价格", "price"]);
    let qty_col = find_col(&["成交数量", "数量", "成交量", "qty", "quantity", "volume"]);
    let fee_col = find_col(&["手续费", "佣金", "费用", "fee", "comm"]);
    let note_col = find_col(&["备注", "摘要", "note", "memo"]);
    let (Some(date_col), Some(code_col), Some(side_col), Some(price_col), Some(qty_col)) = (date_col, code_col, side_col, price_col, qty_col) else {
        return Err(format!("表头缺少必要列：日期/代码/方向/价格/数量（表头：{}）", headers.join(" | ")));
    };
    let mut trades = Vec::new();
    for (li, line) in lines.iter().enumerate().skip(header_idx + 1) {
        let cols = split_line(line, delim);
        if cols.is_empty() || cols.len() <= code_col.max(price_col).max(qty_col).max(date_col).max(side_col) {
            continue;
        }
        let sym = crate::util::normalize_symbol(&cols[code_col]);
        if sym.len() != 6 {
            continue;
        }
        let Some(date) = norm_date(&cols[date_col]) else { continue };
        let side_cell = cols[side_col].to_lowercase();
        let side = if side_cell.contains("买") || side_cell.contains("buy") || side_cell == "b" {
            TradeSide::Buy
        } else if side_cell.contains("卖") || side_cell.contains("sell") || side_cell == "s" {
            TradeSide::Sell
        } else {
            continue;
        };
        let price = clean_num(&cols[price_col]);
        let qty = clean_num(&cols[qty_col]);
        if price <= 0.0 || qty <= 0.0 {
            continue;
        }
        let fee = fee_col.and_then(|c| cols.get(c)).map(|s| clean_num(s)).unwrap_or(0.0);
        let name = name_col.and_then(|c| cols.get(c)).cloned().unwrap_or_default();
        let note = note_col.and_then(|c| cols.get(c)).cloned().unwrap_or_default();
        trades.push(TradeRecord {
            id: format!("csv_{}_{}", crate::util::now_ts(), li),
            date,
            symbol: sym.clone(),
            name: if name.is_empty() { sym } else { name },
            side,
            price,
            qty,
            fee,
            playbook: "导入".into(),
            note: if note.is_empty() { "CSV导入".into() } else { note },
        });
    }
    if trades.is_empty() {
        return Err("CSV 中未解析到有效成交记录".into());
    }
    Ok(trades)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_broker_csv() {
        let csv = "成交日期,证券代码,证券名称,操作,成交价格,成交数量,手续费\n2026-12-29,600519,贵州茅台,证券买入,1535.00,\"100\",5.00\n2026/12/29,000001,平安银行,证券卖出,12.10,200,4.8\n";
        let rows = import_trades_csv(csv).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].symbol, "600519");
        assert_eq!(rows[0].side, TradeSide::Buy);
        assert_eq!(rows[0].qty, 100.0);
        assert_eq!(rows[1].side, TradeSide::Sell);
        assert_eq!(rows[1].date, "2026-12-29");
        let eng = "date,code,name,side,price,qty,fee\n20261229,300750,宁德时代,buy,250.5,100,5\n";
        assert_eq!(import_trades_csv(eng).unwrap().len(), 1);
        assert!(import_trades_csv("not a csv").is_err());
    }

    #[test]
    fn imports_broker_csv_rejects_non_ascii_invalid_date() {
        let bad_only = "成交日期,证券代码,证券名称,操作,成交价格,成交数量,手续费\n2026-12-中文,600519,贵州茅台,证券买入,1535.00,100,5.00\n";
        assert!(import_trades_csv(bad_only).is_err());
        assert!(import_trades_csv(&bad_only.replace('-', "/")).is_err());
        let mixed = "成交日期,证券代码,证券名称,操作,成交价格,成交数量,手续费\n2026-12-中文,600519,贵州茅台,证券买入,1535.00,100,5.00\n2026-12-29,000001,平安银行,证券卖出,12.10,200,4.8\n";
        let rows = import_trades_csv(mixed).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].symbol, "000001");
    }
    use super::*;

    #[test]
    fn settings_and_journal_roundtrip() {
        let dir = std::env::temp_dir().join(format!("vernier_test_{}", crate::util::now_ts()));
        let store = Store::new(&dir);
        let mut s = store.settings();
        assert_eq!(s.theme, "light");
        assert!(!s.watchlist.is_empty());
        s.theme = "dark".into();
        s.watchlist.push("000001".into());
        store.save_settings(&s);
        let s2 = store.settings();
        assert_eq!(s2.theme, "dark");
        assert!(s2.watchlist.contains(&"000001".to_string()));
        let (port, token) = store.ensure_api_token();
        assert!(port > 0 && token.len() == 32);
        let info = store.local_api_info().unwrap();
        assert_eq!(info.token, token);
        let mut j = JournalData::default();
        j.entries.push(JournalEntry { id: "x".into(), ..Default::default() });
        store.save_journal(&j);
        assert_eq!(store.journal().entries.len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }
}
