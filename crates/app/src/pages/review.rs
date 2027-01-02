//! 短线复盘：真实涨停/炸板/跌停/昨日涨停池 + 情绪周期 + 连板天梯 + 板块轮动 + 龙虎榜 + 快讯 + DeepSeek 复盘 + 交易日志/明日验证。

use crate::state::VernierApp;
use crate::widgets::*;
use gpui::prelude::*;
use gpui::{div, px, rgb, ClickEvent, Context, Div, FontWeight};
use vernier_core::journal::PLAYBOOKS;
use vernier_core::util::{money, pct};

impl VernierApp {
    pub fn page_review(&mut self, cx: &mut Context<Self>) -> Div {
        let t = self.theme();
        let mut root = div().flex().flex_col().gap(px(14.)).w_full();
        let right = div().flex().flex_row().gap(px(6.)).flex_wrap()
            .child(btn(t, "rev-ai", if self.review.ai_running { "AI 复盘中…" } else { "DeepSeek 复盘" }, false, self.review.ai_running).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.run_review_ai(cx))))
            .child(btn(t, "rev-refresh", if self.review.loading { "刷新中…" } else { "刷新复盘" }, true, self.review.loading).on_click(cx.listener(|this, _: &ClickEvent, _, cx| { this.review.snapshot = None; this.load_review(cx); })));
        root = root.child(page_title(t, "短线复盘", "", Some(right)));
        if let Some(e) = &self.review.error { root = root.child(banner(t, &format!("加载失败：{e}"), t.up)); }

        let tab = self.review.tab;
        let mut tabs = tab_bar(t);
        tabs = tabs
            .child(tab_btn(t, "rev-tab-market", "市场复盘", tab == 0).on_click(cx.listener(|this, _: &ClickEvent, _, cx| { this.review.tab = 0; cx.notify(); })))
            .child(tab_btn(t, "rev-tab-journal", format!("交易日志 {}", self.review.journal.entries.len()), tab == 1).on_click(cx.listener(|this, _: &ClickEvent, _, cx| { this.review.tab = 1; cx.notify(); })))
            .child(tab_btn(t, "rev-tab-verify", format!("明日验证 {}", self.review.journal.verifications.len()), tab == 2).on_click(cx.listener(|this, _: &ClickEvent, _, cx| { this.review.tab = 2; cx.notify(); })));
        root = root.child(tabs);

        match tab {
            0 => {
                if let Some(snap) = self.review.snapshot.clone() {
                    let emo = &snap.emotion;
                    let date_display = if snap.date.len() == 8 { format!("{}-{}-{}", &snap.date[0..4], &snap.date[4..6], &snap.date[6..8]) } else { snap.date.clone() };
                    let emotion_card = card(t)
                        .child(section_header(t, "市场情绪", None).child(tag(t, date_display, t.muted)))
                        .child(score_gauge(t, emo.score, &emo.phase, &format!("涨停 {} · 炸板 {} · 跌停 {} · 最高 {} 板", emo.limit_up, emo.broken, emo.limit_down, emo.max_streak)))
                        .child(div().text_size(px(10.)).text_color(rgb(t.faint)).child("口径：35% 热度 + 40% 赚钱效应 + 25% 结构 − 25% 跌停压力（0–100，与行情总览一致）"))
                        .child(divider(t))
                        .child(div().flex().flex_row().gap(px(2.)).flex_wrap().w_full()
                            .child(metric(t, "昨日涨停溢价", format!("{:+.2}%", emo.yesterday_premium), Some(format!("{} 只", snap.yesterday_pool.len())), Some(t.change_color(emo.yesterday_premium))))
                            .child(metric(t, "晋级率", format!("{:.1}%", emo.promotion_rate), Some("昨日涨停续板".into()), None))
                            .child(metric(t, "炸板率", format!("{:.1}%", emo.broken_rate), None, Some(t.warn)))
                            .child(metric(t, "首板 / 高度", format!("{} / {}板", emo.first_board, emo.max_streak), None, None))
                            .child(metric(t, "涨 / 跌家数", format!("{} / {}", emo.up_count, emo.down_count), None, Some(t.change_color(emo.up_count as f64 - emo.down_count as f64))))
                            .child(metric(t, "指数涨跌", pct(emo.index_pct), None, Some(t.change_color(emo.index_pct))))
                            .child(metric(t, "热度 / 赚钱效应 / 结构", format!("{:.0} / {:.0} / {:.0}", emo.heat, emo.profit_effect, emo.structure), None, Some(t.heat_color(emo.heat)))));
                    root = root.child(emotion_card);

                    if !snap.themes.is_empty() {
                        let mut theme_rows = div().flex().flex_col().gap(px(1.)).w_full();
                        theme_rows = theme_rows.child(table_header(t, &[("排名", 44.0, false), ("主线题材", 170.0, false), ("涨跌", 72.0, false), ("热度", 62.0, false), ("阶段", 88.0, false), ("上涨家数", 70.0, false), ("龙头", 0.0, true)]));
                        for (i, th) in snap.themes.iter().take(5).enumerate() {
                            let cells = vec![
                                Cell::w(format!("#{}", i + 1), 44.).bold().color(t.accent),
                                Cell::w(th.name.clone(), 170.).bold(),
                                Cell::w(format!("{:+.2}%", th.change_pct), 72.).color(t.change_color(th.change_pct)),
                                Cell::w(format!("{:.0}", th.heat), 62.).color(t.heat_color(th.heat)),
                                Cell::w(th.stage.clone(), 88.).color(t.muted),
                                Cell::w(format!("{}", th.up_count), 70.),
                                Cell::flex(if th.reason.is_empty() { th.leader.clone() } else { format!("{} · {}", th.leader, th.reason) }).color(t.muted),
                            ];
                            theme_rows = theme_rows.child(table_row(t, &cells, i % 2 == 1));
                        }
                        root = root.child(card(t).child(section_header(t, "主线题材 Top5", None).child(tag(t, format!("{} 个板块", snap.themes.len()), t.warn))).child(theme_rows));
                    }

                    // AI 复盘
                    let mut ai_box = div().flex().flex_col().gap(px(6.)).w_full();
                    if self.review.ai_running { ai_box = ai_box.child(empty_state(t, "DeepSeek 正在撰写复盘…")); }
                    else if let Some(c) = &self.review.ai_comment { ai_box = ai_box.child(div().text_size(px(12.)).line_height(px(19.)).text_color(rgb(t.text)).child(c.clone())); }
                    else if let Some(e) = &self.review.ai_error { ai_box = ai_box.child(banner(t, &format!("AI 复盘失败：{e}"), t.warn)); }
                    else { ai_box = ai_box.child(div().flex().flex_row().items_center().gap(px(8.)).py(px(6.)).child(btn(t, "rev-ai-empty", "生成复盘点评", false, false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.run_review_ai(cx))))); }
                    root = root.child(card(t).child(section_header(t, "AI 复盘", None)).child(ai_box));

                    // 连板天梯
                    let mut ladder = div().flex().flex_col().gap(px(6.)).w_full();
                    if snap.ladder.is_empty() { ladder = ladder.child(empty_state(t, "当前涨停池为空")); }
                    for (streak, stocks) in &snap.ladder {
                        let mut chips = div().flex().flex_row().gap(px(6.)).flex_wrap().flex_1();
                        for s in stocks {
                            let sym = s.symbol.clone();
                            chips = chips.child(
                                div().id(eid(format!("rev-lu-{}", s.symbol))).flex().flex_col().gap(px(2.)).px(px(9.)).py(px(5.)).rounded(px(8.)).bg(rgb(t.surface2)).border_1().border_color(rgb(t.border_soft)).cursor_pointer()
                                    .hover(move |st| st.bg(rgb(t.accent_soft)).border_color(rgb(t.accent)))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.open_stock(sym.clone(), cx)))
                                    .child(div().flex().flex_row().items_center().gap(px(5.)).child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(t.text)).child(format!("{} {}", s.symbol, s.name))).child(div().text_size(px(11.)).text_color(rgb(t.up)).child(format!("{:+.1}%", s.change_pct))))
                                    .child(div().text_size(px(10.)).text_color(rgb(t.muted)).child(format!("{} · {} · 封{} · 开板{}次", if s.reason.is_empty() { &s.industry } else { &s.reason }, if s.boards.is_empty() { s.industry.clone() } else { s.boards.clone() }, money(s.seal_amount), s.open_times))),
                            );
                        }
                        ladder = ladder.child(div().flex().flex_row().gap(px(6.)).items_start().w_full().child(div().w(px(62.)).flex_none().child(tag(t, format!("{}连板", streak), if *streak >= 3 { t.up } else { t.warn }))).child(chips));
                    }
                    root = root.child(card(t).child(section_header(t, "连板天梯", None)).child(ladder));

                    // 炸板/跌停/昨日涨停池
                    let pool_cols = [("股票", 0.0, true), ("涨跌%", 58.0, false), ("行业/原因", 120.0, false), ("开板", 44.0, false), ("封单", 64.0, false)];
                    let pool_table = |title: &'static str, items: &[vernier_core::domain::LimitUpStock], cx: &mut Context<Self>| -> Div {
                        let mut rows = div().flex().flex_col().gap(px(1.)).w_full();
                        if items.is_empty() { rows = rows.child(empty_state(t, "空")); }
                        for (i, s) in items.iter().take(12).enumerate() {
                            let sym = s.symbol.clone();
                            let cells = vec![Cell::flex(format!("{} {}", s.symbol, s.name)).bold(), Cell::w(pct(s.change_pct), 58.).color(t.change_color(s.change_pct)), Cell::w(if s.reason.is_empty() { s.industry.clone() } else { s.reason.clone() }, 120.).color(t.muted), Cell::w(format!("{}", s.open_times), 44.), Cell::w(money(s.seal_amount), 64.)];
                            rows = rows.child(table_row_clickable(t, eid(format!("pool-{}-{i}", title)), &cells, i % 2 == 1).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.open_stock(sym.clone(), cx))));
                        }
                        card(t).flex_1().min_w(px(300.)).child(section_header(t, title, None).child(tag(t, format!("{}", items.len()), t.muted))).child(table_header(t, &pool_cols)).child(rows)
                    };
                    root = root.child(div().flex().flex_row().flex_wrap().gap(px(14.)).items_start().w_full()
                        .child(pool_table("炸板池", &snap.broken_pool, cx))
                        .child(pool_table("跌停池", &snap.limit_down_pool, cx))
                        .child(pool_table("昨日涨停表现", &snap.yesterday_pool, cx)));

                    // 板块 + 龙虎榜 + 快讯
                    let mut theme_rows = div().flex().flex_col().gap(px(1.)).w_full();
                    theme_rows = theme_rows.child(table_header(t, &[("板块", 110.0, false), ("涨跌", 64.0, false), ("热量", 64.0, false), ("上涨", 50.0, false), ("龙头", 94.0, false), ("阶段", 58.0, false)]));
                    for (i, th) in snap.themes.iter().take(15).enumerate() {
                        let cells = vec![Cell::w(&th.name, 110.).bold(), Cell::w(pct(th.change_pct), 64.).color(t.change_color(th.change_pct)), Cell::w(format!("{:.0}", th.heat), 64.).color(t.heat_color(th.heat)), Cell::w(format!("{}", th.up_count), 50.), Cell::w(&th.leader, 94.), Cell::w(&th.stage, 58.).color(t.accent)];
                        theme_rows = theme_rows.child(table_row(t, &cells, i % 2 == 1));
                    }
                    let theme_card = card(t).flex_1().min_w(px(350.)).child(section_header(t, "板块轮动", None)).child(theme_rows);
                    let mut lhb_rows = div().flex().flex_col().gap(px(1.)).w_full();
                    for (i, l) in snap.lhb.iter().take(10).enumerate() {
                        let cells = vec![Cell::w(l.date.get(5..).unwrap_or(&l.date), 62.).color(t.muted), Cell::flex(format!("{} {}", l.symbol, l.name)).bold(), Cell::w(money(l.net_buy), 72.).color(if l.net_buy >= 0.0 { t.up } else { t.down }), Cell::w(l.reason.chars().take(12).collect::<String>(), 104.).color(t.muted)];
                        lhb_rows = lhb_rows.child(table_row(t, &cells, i % 2 == 1));
                    }
                    let lhb_card = card(t).flex_1().min_w(px(350.)).child(section_header(t, "龙虎榜", None)).child(lhb_rows);
                    let mut news_rows = div().flex().flex_col().gap(px(7.)).w_full();
                    for n in snap.news.iter().take(10) {
                        news_rows = news_rows.child(div().flex().flex_row().items_start().gap(px(6.)).w_full().child(div().mt(px(5.)).w(px(4.)).h(px(4.)).flex_none().rounded(px(99.)).bg(rgb(t.accent))).child(div().flex().flex_col().gap(px(2.)).flex_1().min_w(px(0.)).child(div().text_size(px(11.5)).text_color(rgb(t.text)).child(n.title.clone())).child(div().text_size(px(10.)).text_color(rgb(t.faint)).child(format!("{} · {}", n.source, n.time)))));
                    }
                    let news_card = card(t).flex_1().min_w(px(310.)).child(section_header(t, "快讯", None)).child(news_rows);
                    root = root.child(div().flex().flex_row().flex_wrap().gap(px(14.)).items_start().w_full().child(theme_card).child(lhb_card).child(news_card));
                } else if !self.review.ai_running {
                    root = root.child(card(t).child(empty_state(t, if self.review.loading { "正在加载涨停池、板块、龙虎榜与快讯…" } else { "暂无复盘数据" })));
                }
            }
            1 => {
                let mut play_chips = div().flex().flex_row().gap(px(5.)).flex_wrap();
                for (i, p) in PLAYBOOKS.iter().enumerate() {
                    let active = self.review.playbook_idx % PLAYBOOKS.len() == i;
                    play_chips = play_chips.child(chip_btn(t, eid(format!("rev-pb-{i}")), *p, active).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| { this.review.playbook_idx = i; cx.notify(); })));
                }
                let form = card(t)
                    .child(section_header(t, "新增交易日志", None))
                    .child(div().flex().flex_row().items_end().gap(px(8.)).flex_wrap().w_full()
                        .child(div().w(px(150.)).child(field(t, "股票代码", self.journal_symbol_input.clone())))
                        .child(field(t, "交易计划 / 复盘笔记", self.journal_plan_input.clone()))
                        .child(btn(t, "rev-journal-add", "保存日志", true, false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.add_journal_entry(cx)))))
                    .child(div().flex().flex_row().items_center().gap(px(8.)).flex_wrap()
                        .child(div().text_size(px(10.5)).text_color(rgb(t.muted)).child("方向"))
                        .child(chip_btn(t, "rev-side-buy", "做多", self.review.side_buy).on_click(cx.listener(|this, _: &ClickEvent, _, cx| { this.review.side_buy = true; cx.notify(); })))
                        .child(chip_btn(t, "rev-side-sell", "做空 / 回避", !self.review.side_buy).on_click(cx.listener(|this, _: &ClickEvent, _, cx| { this.review.side_buy = false; cx.notify(); })))
                        .child(div().w(px(1.)).h(px(16.)).bg(rgb(t.border_soft)))
                        .child(div().text_size(px(10.5)).text_color(rgb(t.muted)).child("玩法"))
                        .child(play_chips));
                root = root.child(form);
                let entries = self.review.journal.entries.clone();
                let mut erows = div().flex().flex_col().gap(px(1.)).w_full();
                erows = erows.child(table_header(t, &[("日期", 84.0, false), ("股票", 128.0, false), ("方向", 66.0, false), ("玩法", 54.0, false), ("情绪", 62.0, false), ("连板位置", 70.0, false), ("最大浮盈", 68.0, false), ("最大回撤", 68.0, false), ("计划 / 复盘", 0.0, true)]));
                if entries.is_empty() { erows = erows.child(empty_state(t, "暂无交易日志")); }
                for (i, e) in entries.iter().take(20).enumerate() {
                    let cells = vec![Cell::w(&e.date, 84.).color(t.muted), Cell::w(format!("{} {}", e.symbol, e.name), 128.).bold(), Cell::w(&e.side, 66.), Cell::w(&e.playbook, 54.).color(t.accent), Cell::w(&e.sentiment_tag, 62.).color(t.warn), Cell::w(&e.board_pos, 70.), Cell::w(format!("{:+.2}%", e.max_gain_pct), 68.).color(t.up), Cell::w(format!("{:+.2}%", e.max_drawdown_pct), 68.).color(t.down), Cell::flex(&e.plan)];
                    erows = erows.child(table_row(t, &cells, i % 2 == 1));
                }
                root = root.child(card(t).child(section_header(t, "交易日志", None).child(tag(t, format!("{} 条", entries.len()), t.accent))).child(erows));
                if !self.review.playbook_stats.is_empty() {
                    let mut pbs = div().flex().flex_row().gap(px(6.)).flex_wrap().w_full();
                    for (name, n, a, g) in &self.review.playbook_stats {
                        pbs = pbs.child(stat(t, name, format!("{} 笔", n), Some(format!("平均最大浮盈 {:+.2}% · 平均最大回撤 {:+.2}%", a, g)), None));
                    }
                    root = root.child(card(t).child(section_header(t, "玩法统计", None)).child(pbs));
                }
            }
            _ => {
                let mut vers = div().flex().flex_col().gap(px(1.)).w_full();
                vers = vers.child(table_header(t, &[("日期", 84.0, false), ("股票", 128.0, false), ("方向", 56.0, false), ("验证条件", 280.0, false), ("状态", 68.0, false), ("实际%", 64.0, false), ("对账备注", 0.0, true)]));
                if self.review.journal.verifications.is_empty() { vers = vers.child(empty_state(t, "暂无验证记录")); }
                for (i, v) in self.review.journal.verifications.iter().enumerate() {
                    let cells = vec![Cell::w(&v.date, 84.).color(t.muted), Cell::w(format!("{} {}", v.symbol, v.name), 128.).bold(), Cell::w(&v.direction, 56.), Cell::w(&v.condition, 280.).color(t.muted), Cell::w(&v.status, 68.).color(t.risk_color(&v.status)), Cell::w(v.actual_pct.map(|x| format!("{:+.2}%", x)).unwrap_or_else(|| "--".into()), 64.).color(v.actual_pct.map(|x| t.change_color(x)).unwrap_or(t.muted)), Cell::flex(&v.note)];
                    vers = vers.child(table_row(t, &cells, i % 2 == 1));
                }
                root = root.child(card(t).child(section_header(t, "明日验证", None).child(tag(t, format!("{} 条", self.review.journal.verifications.len()), t.accent))).child(vers));
            }
        }
        root
    }
}
