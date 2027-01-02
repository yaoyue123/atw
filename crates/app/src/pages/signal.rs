//! 信号预警：自选股 19 路真实信号矩阵 + 条件预警（价格/涨跌幅/量比/买点信号）规则与触发记录。

use crate::state::VernierApp;
use crate::widgets::*;
use gpui::prelude::*;
use gpui::{div, px, rgb, ClickEvent, Context, Div, FontWeight};
use vernier_core::alert::rule_description;
use vernier_core::signal::Sensitivity;
use vernier_core::util::pct;

impl VernierApp {
    pub fn page_signal(&mut self, cx: &mut Context<Self>) -> Div {
        let t = self.theme();
        let mut root = div().flex().flex_col().gap(px(14.)).w_full();
        let mut sens = seg_group(t);
        sens = sens
            .child(seg_btn(t, "sig-sens-s", "敏感 5路", self.sensitivity == Sensitivity::Sensitive).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.set_sensitivity(Sensitivity::Sensitive, cx))))
            .child(seg_btn(t, "sig-sens-n", "标准 8路", self.sensitivity == Sensitivity::Standard).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.set_sensitivity(Sensitivity::Standard, cx))))
            .child(seg_btn(t, "sig-sens-t", "严格 9路", self.sensitivity == Sensitivity::Strict).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.set_sensitivity(Sensitivity::Strict, cx))));
        let right = div().flex().flex_row().items_center().gap(px(6.)).flex_wrap()
            .child(sens)
            .child(btn(t, "sig-refresh", if self.signal.loading { "扫描中…" } else { "刷新信号" }, true, self.signal.loading).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.run_signal_monitor(cx))));
        root = root.child(page_title(t, "信号预警", "", Some(right)));
        if let Some(e) = &self.signal.error {
            root = root.child(banner(t, &format!("部分信号加载失败：{e}"), t.warn));
        }

        let buy_cnt = self.signal.items.iter().filter(|x| x.error.is_none() && x.signal.buy_score >= 5).count();
        let sell_cnt = self.signal.items.iter().filter(|x| x.error.is_none() && x.signal.sell_score >= 5).count();
        let active_rules = self.signal.rules.iter().filter(|r| r.enabled && !r.triggered).count();
        let triggered_rules = self.signal.rules.iter().filter(|r| r.triggered).count();

        // 自选信号矩阵
        let cols = [("股票", 122.0, false), ("最新价", 68.0, false), ("涨跌幅", 62.0, false), ("买入", 54.0, false), ("卖出", 54.0, false), ("买组", 46.0, false), ("信号结论", 0.0, true)];
        let mut rows = div().flex().flex_col().gap(px(1.)).w_full();
        if self.signal.items.is_empty() {
            rows = rows.child(empty_state(t, if self.signal.loading { "扫描中…" } else { "暂无信号数据" }));
        }
        for (i, it) in self.signal.items.iter().enumerate() {
            let sym = it.symbol.clone();
            if let Some(e) = &it.error {
                let cells = vec![Cell::w(format!("{} {}", it.symbol, it.name), 122.), Cell::w("—", 68.), Cell::w("—", 62.), Cell::w("—", 54.), Cell::w("—", 54.), Cell::w("—", 46.), Cell::flex(format!("数据获取失败：{}", e))];
                rows = rows.child(table_row(t, &cells, i % 2 == 1));
            } else {
                let sig = &it.signal;
                let verdict_color = if sig.verdict.contains("买入") { t.up } else if sig.verdict.contains("卖出") { t.down } else { t.muted };
                let cells = vec![
                    Cell::w(format!("{} {}", it.symbol, it.name), 122.).bold(),
                    Cell::w(format!("{:.2}", it.price), 68.).color(t.change_color(it.change_pct)),
                    Cell::w(pct(it.change_pct), 62.).color(t.change_color(it.change_pct)),
                    Cell::w(format!("{}/19", sig.buy_score), 54.).color(if sig.buy_score >= 5 { t.up } else { t.muted }),
                    Cell::w(format!("{}/19", sig.sell_score), 54.).color(if sig.sell_score >= 5 { t.down } else { t.muted }),
                    Cell::w(format!("{}", sig.buy_groups), 46.).color(t.muted),
                    Cell::flex(&sig.verdict).color(verdict_color).bold(),
                ];
                rows = rows.child(table_row_clickable(t, eid(format!("sig-row-{i}")), &cells, i % 2 == 1).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.open_stock(sym.clone(), cx))));
            }
        }
        let matrix_card = card(t)
            .child(section_header(t, "自选信号", None).child(tag(t, format!("{} 只", self.signal.items.len()), t.muted)))
            .child(
                div().flex().flex_row().items_center().flex_wrap().w_full().gap(px(2.))
                    .child(metric(t, "监控标的", format!("{}", self.signal.items.len()), None, None))
                    .child(metric(t, "买入信号", format!("{}", buy_cnt), None, Some(t.up)))
                    .child(metric(t, "卖出信号", format!("{}", sell_cnt), None, Some(t.down)))
                    .child(metric(t, "监视中预警", format!("{}", active_rules), Some(format!("已触发 {}", triggered_rules)), None)),
            )
            .child(table_header(t, &cols))
            .child(rows);
        root = root.child(matrix_card);

        // 触发路线
        let triggered_items: Vec<_> = self.signal.items.iter().filter(|x| x.error.is_none()).collect();
        if !triggered_items.is_empty() {
            let mut detail_rows = div().flex().flex_col().gap(px(1.)).w_full();
            for (i, it) in triggered_items.iter().enumerate() {
                let triggered: Vec<String> = it.signal.buy_routes.iter().filter(|r| r.triggered).map(|r| format!("买入 · {}", r.name)).chain(it.signal.sell_routes.iter().filter(|r| r.triggered).map(|r| format!("卖出 · {}", r.name))).collect();
                let mut chips = div().flex().flex_row().gap(px(5.)).flex_wrap().flex_1();
                if triggered.is_empty() {
                    chips = chips.child(div().text_size(px(11.)).text_color(rgb(t.faint)).child("无触发路线"));
                } else {
                    for name in triggered {
                        chips = chips.child(tag(t, &name, if name.starts_with("买入") { t.up } else { t.down }));
                    }
                }
                let verdict_color = if it.signal.verdict.contains("买入") { t.up } else if it.signal.verdict.contains("卖出") { t.down } else { t.muted };
                let sym = it.symbol.clone();
                detail_rows = detail_rows.child(
                    div().id(eid(format!("sig-detail-{}", it.symbol))).flex().flex_row().items_center().gap(px(10.)).px(px(8.)).py(px(6.)).rounded(px(7.)).cursor_pointer()
                        .when(i % 2 == 1, |d| d.bg(rgb(t.row_alt)))
                        .hover(move |s| s.bg(rgb(t.surface2)))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.open_stock(sym.clone(), cx)))
                        .child(div().w(px(152.)).flex_none().child(div().flex().flex_col().gap(px(1.))
                            .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(t.text)).child(format!("{} {}", it.symbol, it.name)))
                            .child(div().text_size(px(10.5)).text_color(rgb(t.change_color(it.change_pct))).child(format!("{:.2} {:+.2}%", it.price, it.change_pct)))))
                        .child(tag(t, &it.signal.verdict, verdict_color))
                        .child(div().w(px(1.)).h(px(20.)).bg(rgb(t.border_soft)))
                        .child(chips),
                );
            }
            root = root.child(card(t).child(section_header(t, "触发路线", None)).child(detail_rows));
        }

        // 新增预警
        let kind = Self::alert_kinds()[self.signal.alert_kind % Self::alert_kinds().len()].clone();
        let add_form = card(t)
            .child(section_header(t, "新增预警", None).child(tag(t, selected_alert_desc(&kind), t.muted)))
            .child(div().flex().flex_row().items_end().gap(px(8.)).flex_wrap().w_full()
                .child(div().w(px(150.)).child(field(t, "股票代码", self.alert_symbol_input.clone())))
                .child(div().flex().flex_col().gap(px(4.)).w(px(130.))
                    .child(div().text_size(px(10.5)).text_color(rgb(t.muted)).child("条件"))
                    .child(chip_btn(t, "alert-kind", format!("{} ▼", kind.label()), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.cycle_alert_kind(cx)))))
                .child(div().w(px(170.)).child(field(t, "阈值", self.alert_threshold_input.clone())))
                .child(btn(t, "alert-add", "添加预警", true, false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.add_alert(cx))))
                .child(btn(t, "alert-check", "立即检测", false, false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.check_alerts(cx)))));
        root = root.child(add_form);

        let rule_cols = [("股票", 110.0, false), ("条件", 0.0, true), ("状态", 74.0, false), ("触发时间", 132.0, false), ("创建时间", 132.0, false), ("操作", 104.0, false)];
        let mut rule_rows = div().flex().flex_col().gap(px(1.)).w_full();
        if self.signal.rules.is_empty() {
            rule_rows = rule_rows.child(empty_state(t, "暂无预警规则"));
        }
        for (i, r) in self.signal.rules.iter().enumerate() {
            let id_del = r.id.clone();
            let id_reset = r.id.clone();
            let state_color = if r.triggered { t.warn } else if r.enabled { t.good } else { t.muted };
            rule_rows = rule_rows.child(
                div().flex().flex_row().items_center().w_full().px(px(10.)).py(px(5.5)).rounded(px(6.)).when(i % 2 == 1, |d| d.bg(rgb(t.row_alt)))
                    .child(div().w(px(110.)).flex_none().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(rgb(t.text)).whitespace_nowrap().child(format!("{} {}", r.symbol, r.name)))
                    .child(div().flex_1().text_size(px(12.)).text_color(rgb(t.text)).child(rule_description(r)))
                    .child(div().w(px(74.)).flex_none().child(tag(t, if r.triggered { "已触发" } else if r.enabled { "监视中" } else { "停用" }, state_color)))
                    .child(div().w(px(132.)).flex_none().text_size(px(11.)).text_color(rgb(t.muted)).child(if r.triggered_at.is_empty() { "--".into() } else { r.triggered_at.clone() }))
                    .child(div().w(px(132.)).flex_none().text_size(px(11.)).text_color(rgb(t.muted)).child(r.created_at.clone()))
                    .child(div().w(px(104.)).flex_none().flex().flex_row().justify_end().gap(px(4.))
                        .child(chip_btn(t, eid(format!("alert-reset-{}", r.id)), "重置", false).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.reset_alert(id_reset.clone(), cx))))
                        .child(chip_btn(t, eid(format!("alert-del-{}", r.id)), "删除", false).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.delete_alert(id_del.clone(), cx))))),
            );
        }
        root = root.child(card(t).child(section_header(t, "预警规则", None).child(tag(t, format!("{} 条", self.signal.rules.len()), t.muted))).child(table_header(t, &rule_cols)).child(rule_rows));

        let mut ev_box = div().flex().flex_col().gap(px(2.)).w_full();
        if self.signal.events.is_empty() {
            ev_box = ev_box.child(empty_state(t, "暂无触发记录"));
        }
        for (i, e) in self.signal.events.iter().take(20).enumerate() {
            ev_box = ev_box.child(div().flex().flex_row().items_center().gap(px(8.)).px(px(8.)).py(px(6.)).rounded(px(7.)).when(i % 2 == 1, |d| d.bg(rgb(t.row_alt))).child(div().w(px(5.)).h(px(5.)).rounded(px(99.)).bg(rgb(t.warn))).child(div().w(px(136.)).flex_none().text_size(px(10.5)).text_color(rgb(t.faint)).child(e.time.clone())).child(div().flex_1().text_size(px(12.)).text_color(rgb(t.text)).child(e.message.clone())));
        }
        root = root.child(card(t)
            .child(section_header(t, "触发记录", None).child(div().flex().flex_row().items_center().gap(px(6.))
                .child(tag(t, format!("{} 条", self.signal.events.len()), t.muted))
                .child(btn(t, "alert-clear-events", "清空", false, self.signal.events.is_empty()).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.clear_alert_events(cx))))))
            .child(ev_box));
        root
    }
}

fn selected_alert_desc(kind: &vernier_core::alert::AlertKind) -> &'static str {
    use vernier_core::alert::AlertKind::*;
    match kind {
        PriceAbove | PriceBelow => "价格阈值（元）",
        PctAbove | PctBelow => "百分比阈值（%）",
        VolumeRatioAbove => "量比阈值",
        SignalBuy => "买入信号路数",
    }
}
