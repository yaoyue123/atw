//! 技术指标与筹码分布。
//!
//! 覆盖 go-stock 15+ 路信号所用指标、TradingAgents 技术面工具与 Vibe-Quant 因子计算。
//! 所有函数对短序列安全（不足周期返回 NaN / 0），无外部依赖。

use crate::domain::{Bar, ChipDistribution, FactorField, Fundamentals, IndicatorSnapshot, StockSeries};
use crate::util::{corr, mean, stdev};

pub fn sma(values: &[f64], n: usize) -> Vec<f64> {
    let mut out = vec![f64::NAN; values.len()];
    if n == 0 || values.len() < n {
        return out;
    }
    let mut sum = 0.0;
    for i in 0..values.len() {
        sum += values[i];
        if i >= n {
            sum -= values[i - n];
        }
        if i + 1 >= n {
            out[i] = sum / n as f64;
        }
    }
    out
}

pub fn ema(values: &[f64], n: usize) -> Vec<f64> {
    let mut out = vec![f64::NAN; values.len()];
    if n == 0 || values.is_empty() {
        return out;
    }
    let k = 2.0 / (n as f64 + 1.0);
    let mut prev = values[0];
    out[0] = prev;
    for i in 1..values.len() {
        prev = values[i] * k + prev * (1.0 - k);
        out[i] = prev;
    }
    out
}

/// Wilder 平滑（RSI/ATR/ADX 共用）。
pub fn wilder(values: &[f64], n: usize) -> Vec<f64> {
    let mut out = vec![f64::NAN; values.len()];
    if n == 0 || values.len() < n {
        return out;
    }
    let mut sum: f64 = values[..n].iter().sum();
    out[n - 1] = sum / n as f64;
    for i in n..values.len() {
        sum = out[i - 1] * (n as f64 - 1.0) + values[i];
        out[i] = sum / n as f64;
    }
    out
}

fn last_valid(v: &[f64]) -> f64 {
    v.iter().rev().find(|x| x.is_finite()).copied().unwrap_or(f64::NAN)
}

pub fn rsi(closes: &[f64], n: usize) -> Vec<f64> {
    let mut out = vec![f64::NAN; closes.len()];
    if closes.len() <= n {
        return out;
    }
    let mut gains = vec![0.0; closes.len()];
    let mut losses = vec![0.0; closes.len()];
    for i in 1..closes.len() {
        let d = closes[i] - closes[i - 1];
        gains[i] = d.max(0.0);
        losses[i] = (-d).max(0.0);
    }
    let ag = wilder(&gains, n);
    let al = wilder(&losses, n);
    for i in 0..closes.len() {
        if ag[i].is_finite() && al[i].is_finite() {
            out[i] = if al[i] <= 1e-12 {
                100.0
            } else {
                100.0 - 100.0 / (1.0 + ag[i] / al[i])
            };
        }
    }
    out
}

pub fn macd(closes: &[f64]) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
    let e12 = ema(closes, 12);
    let e26 = ema(closes, 26);
    let dif: Vec<f64> = (0..closes.len()).map(|i| e12[i] - e26[i]).collect();
    let dea = ema(&dif, 9);
    let hist: Vec<f64> = (0..closes.len()).map(|i| (dif[i] - dea[i]) * 2.0).collect();
    (dif, dea, hist)
}

pub fn kdj(bars: &[Bar], n: usize) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
    let len = bars.len();
    let mut k = vec![f64::NAN; len];
    let mut d = vec![f64::NAN; len];
    let mut j = vec![f64::NAN; len];
    let mut prev_k = 50.0;
    let mut prev_d = 50.0;
    for i in 0..len {
        if i + 1 < n {
            continue;
        }
        let lo = bars[i + 1 - n..=i].iter().map(|b| b.low).fold(f64::INFINITY, f64::min);
        let hi = bars[i + 1 - n..=i].iter().map(|b| b.high).fold(f64::NEG_INFINITY, f64::max);
        let rsv = if hi - lo <= 1e-12 {
            50.0
        } else {
            (bars[i].close - lo) / (hi - lo) * 100.0
        };
        prev_k = prev_k * 2.0 / 3.0 + rsv / 3.0;
        prev_d = prev_d * 2.0 / 3.0 + prev_k / 3.0;
        k[i] = prev_k;
        d[i] = prev_d;
        j[i] = 3.0 * prev_k - 2.0 * prev_d;
    }
    (k, d, j)
}

pub fn boll(closes: &[f64], n: usize, mult: f64) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
    let mid = sma(closes, n);
    let len = closes.len();
    let mut up = vec![f64::NAN; len];
    let mut lo = vec![f64::NAN; len];
    for i in 0..len {
        if mid[i].is_finite() && i + 1 >= n {
            let slice = &closes[i + 1 - n..=i];
            let m = mid[i];
            let sd = (slice.iter().map(|x| (x - m).powi(2)).sum::<f64>() / n as f64).sqrt();
            up[i] = m + mult * sd;
            lo[i] = m - mult * sd;
        }
    }
    (up, mid, lo)
}

pub fn true_ranges(bars: &[Bar]) -> Vec<f64> {
    let mut tr = vec![0.0; bars.len()];
    for i in 0..bars.len() {
        if i == 0 {
            tr[i] = bars[i].high - bars[i].low;
        } else {
            let pc = bars[i - 1].close;
            tr[i] = (bars[i].high - bars[i].low)
                .max((bars[i].high - pc).abs())
                .max((bars[i].low - pc).abs());
        }
    }
    tr
}

pub fn atr(bars: &[Bar], n: usize) -> Vec<f64> {
    wilder(&true_ranges(bars), n)
}

pub fn cci(bars: &[Bar], n: usize) -> Vec<f64> {
    let len = bars.len();
    let mut out = vec![f64::NAN; len];
    for i in 0..len {
        if i + 1 < n {
            continue;
        }
        let slice = &bars[i + 1 - n..=i];
        let tp: Vec<f64> = slice.iter().map(|b| (b.high + b.low + b.close) / 3.0).collect();
        let m = mean(&tp);
        let md = tp.iter().map(|x| (x - m).abs()).sum::<f64>() / n as f64;
        if md > 1e-12 {
            out[i] = (tp[n - 1] - m) / (0.015 * md);
        }
    }
    out
}

pub fn bias(closes: &[f64], n: usize) -> Vec<f64> {
    let ma = sma(closes, n);
    (0..closes.len())
        .map(|i| if ma[i].is_finite() && ma[i] != 0.0 { closes[i] / ma[i] - 1.0 } else { f64::NAN })
        .collect()
}

/// 资金流量指标 MFI。
pub fn mfi(bars: &[Bar], n: usize) -> Vec<f64> {
    let len = bars.len();
    let mut out = vec![f64::NAN; len];
    if len <= n {
        return out;
    }
    let mut pos = vec![0.0; len];
    let mut neg = vec![0.0; len];
    for i in 1..len {
        let tp = (bars[i].high + bars[i].low + bars[i].close) / 3.0;
        let ptp = (bars[i - 1].high + bars[i - 1].low + bars[i - 1].close) / 3.0;
        let mf = tp * bars[i].volume;
        if tp > ptp {
            pos[i] = mf;
        } else if tp < ptp {
            neg[i] = mf;
        }
    }
    let mut sp = 0.0;
    let mut sn = 0.0;
    for i in 0..len {
        sp += pos[i];
        sn += neg[i];
        if i >= n {
            sp -= pos[i - n];
            sn -= neg[i - n];
        }
        if i + 1 >= n && i > 0 {
            out[i] = if sn <= 1e-12 {
                100.0
            } else {
                100.0 - 100.0 / (1.0 + sp / sn)
            };
        }
    }
    out
}

/// Chaikin 资金流 CMF。
pub fn cmf(bars: &[Bar], n: usize) -> Vec<f64> {
    let len = bars.len();
    let mut out = vec![f64::NAN; len];
    let mut mfv = vec![0.0; len];
    let mut vol = vec![0.0; len];
    for i in 0..len {
        let range = bars[i].high - bars[i].low;
        let m = if range > 1e-12 {
            ((bars[i].close - bars[i].low) - (bars[i].high - bars[i].close)) / range
        } else {
            0.0
        };
        mfv[i] = m * bars[i].volume;
        vol[i] = bars[i].volume;
    }
    let mut sm = 0.0;
    let mut sv = 0.0;
    for i in 0..len {
        sm += mfv[i];
        sv += vol[i];
        if i >= n {
            sm -= mfv[i - n];
            sv -= vol[i - n];
        }
        if i + 1 >= n && sv > 1e-12 {
            out[i] = sm / sv;
        }
    }
    out
}

pub fn adx(bars: &[Bar], n: usize) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
    let len = bars.len();
    let mut plus_dm = vec![0.0; len];
    let mut minus_dm = vec![0.0; len];
    for i in 1..len {
        let up = bars[i].high - bars[i - 1].high;
        let down = bars[i - 1].low - bars[i].low;
        if up > down && up > 0.0 {
            plus_dm[i] = up;
        }
        if down > up && down > 0.0 {
            minus_dm[i] = down;
        }
    }
    let tr = wilder(&true_ranges(bars), n);
    let pdi_s = wilder(&plus_dm, n);
    let mdi_s = wilder(&minus_dm, n);
    let mut pdi = vec![f64::NAN; len];
    let mut mdi = vec![f64::NAN; len];
    let mut dx = vec![0.0; len];
    for i in 0..len {
        if tr[i].is_finite() && tr[i] > 1e-12 {
            pdi[i] = 100.0 * pdi_s[i] / tr[i];
            mdi[i] = 100.0 * mdi_s[i] / tr[i];
            let s = pdi[i] + mdi[i];
            if s > 1e-12 {
                dx[i] = 100.0 * (pdi[i] - mdi[i]).abs() / s;
            }
        }
    }
    let adx = wilder(&dx, n);
    (adx, pdi, mdi)
}

pub fn trix(closes: &[f64], n: usize) -> Vec<f64> {
    let e1 = ema(closes, n);
    let e2 = ema(&e1, n);
    let e3 = ema(&e2, n);
    (0..closes.len())
        .map(|i| {
            if i == 0 || e3[i - 1].abs() < 1e-12 || !e3[i].is_finite() {
                f64::NAN
            } else {
                (e3[i] / e3[i - 1] - 1.0) * 100.0
            }
        })
        .collect()
}

/// TEMA（三重指数移动平均）。
pub fn tema(closes: &[f64], n: usize) -> Vec<f64> {
    let e1 = ema(closes, n);
    let e2 = ema(&e1, n);
    let e3 = ema(&e2, n);
    (0..closes.len()).map(|i| 3.0 * e1[i] - 3.0 * e2[i] + e3[i]).collect()
}

/// BBI 多空指标。
pub fn bbi(closes: &[f64]) -> Vec<f64> {
    let m3 = sma(closes, 3);
    let m6 = sma(closes, 6);
    let m12 = sma(closes, 12);
    let m24 = sma(closes, 24);
    (0..closes.len()).map(|i| (m3[i] + m6[i] + m12[i] + m24[i]) / 4.0).collect()
}

/// 成交量加权均价（滚动 VWAP）。
pub fn rolling_vwap(bars: &[Bar], n: usize) -> Vec<f64> {
    let len = bars.len();
    let mut out = vec![f64::NAN; len];
    for i in 0..len {
        if i + 1 < n {
            continue;
        }
        let slice = &bars[i + 1 - n..=i];
        let vol: f64 = slice.iter().map(|b| b.volume).sum();
        if vol > 1e-12 {
            let amt: f64 = slice.iter().map(|b| (b.high + b.low + b.close) / 3.0 * b.volume).sum();
            out[i] = amt / vol;
        }
    }
    out
}

/// Supertrend（ATR 通道）。
pub fn supertrend(bars: &[Bar], n: usize, mult: f64) -> (Vec<f64>, Vec<bool>) {
    let len = bars.len();
    let a = atr(bars, n);
    let mut st = vec![f64::NAN; len];
    let mut up = vec![false; len];
    let mut prev_upper = f64::NAN;
    let mut prev_lower = f64::NAN;
    let mut prev_st = f64::NAN;
    let mut prev_up = true;
    for i in 0..len {
        if !a[i].is_finite() {
            continue;
        }
        let hl2 = (bars[i].high + bars[i].low) / 2.0;
        let mut upper = hl2 + mult * a[i];
        let mut lower = hl2 - mult * a[i];
        if prev_upper.is_finite() && bars[i].close <= prev_upper {
            upper = upper.min(prev_upper);
        } else {
            prev_upper = upper;
        }
        if prev_lower.is_finite() && bars[i].close >= prev_lower {
            lower = lower.max(prev_lower);
        } else {
            prev_lower = lower;
        }
        if !prev_st.is_finite() {
            prev_st = lower;
            prev_up = true;
        } else if prev_up && bars[i].close < prev_st {
            prev_up = false;
            prev_st = upper;
        } else if !prev_up && bars[i].close > prev_st {
            prev_up = true;
            prev_st = lower;
        }
        st[i] = prev_st;
        up[i] = prev_up;
    }
    (st, up)
}

/// SMI（随机动量指数简化版）。
pub fn smi(bars: &[Bar], n: usize, smooth: usize) -> Vec<f64> {
    let len = bars.len();
    if len <= n {
        return vec![f64::NAN; len];
    }
    let mut raw = vec![0.0; len];
    for i in n..len {
        let hi = bars[i - n..=i].iter().map(|b| b.high).fold(f64::NEG_INFINITY, f64::max);
        let lo = bars[i - n..=i].iter().map(|b| b.low).fold(f64::INFINITY, f64::min);
        let c = bars[i].close;
        let hl = (hi + lo) / 2.0;
        let r = (hi - lo) / 2.0;
        raw[i] = if r > 1e-12 { 200.0 * (c - hl) / r } else { 0.0 };
    }
    let e1 = ema(&raw, smooth);
    let e2 = ema(&e1, smooth);
    e2
}

pub fn compute_snapshot(bars: &[Bar]) -> IndicatorSnapshot {
    let closes: Vec<f64> = bars.iter().map(|b| b.close).collect();
    let mut snap = IndicatorSnapshot::default();
    if closes.is_empty() {
        return snap;
    }
    let m5 = sma(&closes, 5);
    let m10 = sma(&closes, 10);
    let m20 = sma(&closes, 20);
    let m60 = sma(&closes, 60);
    let e12 = ema(&closes, 12);
    let e26 = ema(&closes, 26);
    let (dif, dea, hist) = macd(&closes);
    let r6 = rsi(&closes, 6);
    let r14 = rsi(&closes, 14);
    let (k, d, j) = kdj(bars, 9);
    let (bu, bm, bl) = boll(&closes, 20, 2.0);
    let a = atr(bars, 14);
    let c = cci(bars, 14);
    let b5 = bias(&closes, 5);
    let b10 = bias(&closes, 10);
    let b20 = bias(&closes, 20);
    let mf = mfi(bars, 14);
    let cm = cmf(bars, 20);
    let (ad, _pdi, _mdi) = adx(bars, 14);
    let tr = trix(&closes, 12);
    let te = tema(&closes, 10);
    let bb = bbi(&closes);
    let vw = rolling_vwap(bars, 20);
    let (st, stu) = supertrend(bars, 10, 3.0);
    let sm = smi(bars, 14, 3);
    let n = bars.len();
    let vol5: f64 = if n > 5 {
        bars[n - 6..n - 1].iter().map(|b| b.volume).sum::<f64>() / 5.0
    } else {
        0.0
    };
    let last_vol = bars.last().map(|b| b.volume).unwrap_or(0.0);
    snap.ma5 = last_valid(&m5);
    snap.ma10 = last_valid(&m10);
    snap.ma20 = last_valid(&m20);
    snap.ma60 = last_valid(&m60);
    snap.ema12 = last_valid(&e12);
    snap.ema26 = last_valid(&e26);
    snap.macd_dif = dif.last().copied().unwrap_or(f64::NAN);
    snap.macd_dea = dea.last().copied().unwrap_or(f64::NAN);
    snap.macd_hist = hist.last().copied().unwrap_or(f64::NAN);
    snap.rsi6 = last_valid(&r6);
    snap.rsi14 = last_valid(&r14);
    snap.kdj_k = last_valid(&k);
    snap.kdj_d = last_valid(&d);
    snap.kdj_j = last_valid(&j);
    snap.boll_upper = last_valid(&bu);
    snap.boll_mid = last_valid(&bm);
    snap.boll_lower = last_valid(&bl);
    snap.atr14 = last_valid(&a);
    snap.cci14 = last_valid(&c);
    snap.bias5 = last_valid(&b5) * 100.0;
    snap.bias10 = last_valid(&b10) * 100.0;
    snap.bias20 = last_valid(&b20) * 100.0;
    snap.mfi14 = last_valid(&mf);
    snap.cmf20 = last_valid(&cm);
    snap.adx14 = last_valid(&ad);
    snap.trix = last_valid(&tr);
    snap.tema = last_valid(&te);
    snap.bbi = last_valid(&bb);
    snap.vwap = last_valid(&vw);
    snap.supertrend = last_valid(&st);
    snap.supertrend_up = stu.last().copied().unwrap_or(false);
    snap.smi = last_valid(&sm);
    snap.volume_ratio5 = if vol5 > 1e-12 { last_vol / vol5 } else { 1.0 };
    snap
}

/// 本地筹码分布（CYQ：按换手率衰减、三角形分布到当日价格区间，参考 a-stock-data 的本地推断方案）。
pub fn chip_distribution(bars: &[Bar], bins: usize) -> ChipDistribution {
    let mut out = ChipDistribution::default();
    if bins < 4 || bars.len() < 5 {
        return out;
    }
    let slice = if bars.len() > 240 { &bars[bars.len() - 240..] } else { bars };
    let hi = slice.iter().map(|b| b.high).fold(f64::NEG_INFINITY, f64::max);
    let lo = slice.iter().map(|b| b.low).fold(f64::INFINITY, f64::min);
    if !(hi > lo) {
        return out;
    }
    let step = (hi - lo) / bins as f64;
    let mut weights = vec![0.0f64; bins];
    for b in slice {
        // 换手率缺失时用 3% 作为经验值。
        let turnover = if b.turnover > 0.0 { (b.turnover / 100.0).min(0.35) } else { 0.03 };
        let decay = 1.0 - turnover;
        for w in weights.iter_mut() {
            *w *= decay;
        }
        let avg = (b.high + b.low + b.close) / 3.0;
        let half = (b.high - b.low) / 2.0;
        for (i, w) in weights.iter_mut().enumerate() {
            let center = lo + step * (i as f64 + 0.5);
            let distance = (center - avg).abs();
            let tri = if half > 0.0 && distance <= half { 1.0 - distance / half } else { 0.0 };
            *w += turnover * tri;
        }
    }
    let total: f64 = weights.iter().sum();
    if total <= 1e-12 {
        return out;
    }
    let norm: Vec<f64> = weights.iter().map(|w| w / total).collect();
    let last = slice.last().map(|b| b.close).unwrap_or(0.0);
    let mut profit = 0.0;
    let mut avg = 0.0;
    let mut hist = Vec::with_capacity(bins);
    for (i, w) in norm.iter().enumerate() {
        let center = lo + step * (i as f64 + 0.5);
        avg += center * w;
        if center <= last {
            profit += w;
        }
        hist.push((center, *w * 100.0));
    }
    let percentile = |p: f64| -> f64 {
        let mut acc = 0.0;
        for (i, w) in norm.iter().enumerate() {
            acc += w;
            if acc >= p {
                return lo + step * (i as f64 + 0.5);
            }
        }
        hi
    };
    let l90 = percentile(0.05);
    let h90 = percentile(0.95);
    let l70 = percentile(0.15);
    let h70 = percentile(0.85);
    out.profit_ratio = profit * 100.0;
    out.avg_cost = avg;
    out.cost90_low = l90;
    out.cost90_high = h90;
    out.concentration90 = if avg > 0.0 { (h90 - l90) / avg * 100.0 } else { 0.0 };
    out.cost70_low = l70;
    out.cost70_high = h70;
    out.concentration70 = if avg > 0.0 { (h70 - l70) / avg * 100.0 } else { 0.0 };
    out.histogram = hist;
    out
}

/// 计算因子字段在某只股票上的当前值（Vibe-Quant 因子体系）。idx 为 bar 下标。
/// 返回截至 idx 当日已公告的 PIT 财务快照；无 PIT 数据时退回静态快照。
pub fn fundamentals_asof(series: &StockSeries, idx: usize) -> Fundamentals {
    let bars = &series.bars;
    if series.pit.is_empty() || bars.is_empty() {
        return series.fundamentals.clone();
    }
    let date = &bars[idx.min(bars.len() - 1)].date;
    let report = series
        .pit
        .iter()
        .filter(|r| {
            let notice = if r.notice_date.is_empty() { &r.report_date } else { &r.notice_date };
            notice.as_str() <= date.as_str()
        })
        .max_by(|a, b| a.report_date.cmp(&b.report_date));
    match report {
        Some(r) => r.apply_to(&series.fundamentals),
        None => series.fundamentals.clone(),
    }
}

pub fn factor_value(series: &StockSeries, idx: usize, field: FactorField) -> f64 {
    let bars = &series.bars;
    if bars.is_empty() {
        return f64::NAN;
    }
    let idx = idx.min(bars.len() - 1);
    let f_owned = fundamentals_asof(series, idx);
    let f = &f_owned;
    let close = bars[idx].close;
    let slice = &bars[..=idx];
    let closes: Vec<f64> = slice.iter().map(|b| b.close).collect();
    let ret = |n: usize| -> f64 {
        if closes.len() <= n {
            return f64::NAN;
        }
        let prev = closes[closes.len() - 1 - n];
        if prev > 0.0 { closes[closes.len() - 1] / prev - 1.0 } else { f64::NAN }
    };
    let vol = |n: usize| -> f64 {
        if closes.len() <= n {
            return f64::NAN;
        }
        let rets: Vec<f64> = closes[closes.len() - n..]
            .windows(2)
            .map(|w| if w[0] > 0.0 { w[1] / w[0] - 1.0 } else { 0.0 })
            .collect();
        stdev(&rets) * (252.0_f64).sqrt()
    };
    let turn20 = if slice.len() >= 20 {
        mean(&slice[slice.len() - 20..].iter().map(|b| b.turnover).collect::<Vec<_>>())
    } else {
        mean(&slice.iter().map(|b| b.turnover).collect::<Vec<_>>())
    };
    let turn_std20 = if slice.len() >= 20 {
        stdev(&slice[slice.len() - 20..].iter().map(|b| b.turnover).collect::<Vec<_>>())
    } else {
        0.0
    };
    let amount20 = if slice.len() >= 20 {
        mean(&slice[slice.len() - 20..].iter().map(|b| b.amount).collect::<Vec<_>>())
    } else {
        mean(&slice.iter().map(|b| b.amount).collect::<Vec<_>>())
    };
    let ma = |n: usize| -> f64 {
        if slice.len() < n {
            f64::NAN
        } else {
            mean(&slice[slice.len() - n..].iter().map(|b| b.close).collect::<Vec<_>>())
        }
    };
    let bias_n = |n: usize| -> f64 {
        let m = ma(n);
        if m.is_finite() && m > 0.0 { close / m - 1.0 } else { f64::NAN }
    };
    let pv_corr60 = if slice.len() >= 61 {
        let seg = &slice[slice.len() - 61..];
        let pr: Vec<f64> = seg.windows(2).map(|w| w[1].close / w[0].close.max(1e-9)).collect();
        let vr: Vec<f64> = seg.windows(2).map(|w| (1.0 + w[1].volume / w[0].volume.max(1.0)).ln()).collect();
        corr(&pr, &vr)
    } else {
        f64::NAN
    };
    let turn_corr20 = if slice.len() >= 21 {
        let seg = &slice[slice.len() - 21..];
        let c: Vec<f64> = seg.iter().map(|b| b.close).collect();
        let t: Vec<f64> = seg.iter().map(|b| b.turnover).collect();
        corr(&c, &t)
    } else {
        f64::NAN
    };
    let last = slice.last();
    match field {
        FactorField::Close => close,
        FactorField::Cap => {
            let base = bars.first().map(|b| b.close).unwrap_or(1.0);
            if base > 0.0 { f.cap * close / base } else { f.cap }
        }
        FactorField::FloatCap => {
            let base = bars.first().map(|b| b.close).unwrap_or(1.0);
            if base > 0.0 { f.float_cap * close / base } else { f.float_cap }
        }
        FactorField::Pe => f.pe,
        FactorField::Pb => f.pb,
        FactorField::Ps => f.ps,
        FactorField::Pcf => f.pcf,
        FactorField::DivYield => f.div_yield,
        FactorField::Roe => f.roe,
        FactorField::GrossMargin => f.gross_margin,
        FactorField::NetMargin => f.net_margin,
        FactorField::SalesYoy => f.sales_yoy,
        FactorField::ProfitYoy => f.profit_yoy,
        FactorField::QSalesYoy => f.q_sales_yoy,
        FactorField::QProfitYoy => f.q_profit_yoy,
        FactorField::OcfMargin => f.ocf_margin,
        FactorField::Ret5 => ret(5),
        FactorField::Ret20 => ret(20),
        FactorField::Ret60 => ret(60),
        FactorField::Ret120 => ret(120),
        FactorField::Ret250 => ret(250),
        FactorField::Vol20 => vol(20),
        FactorField::Vol60 => vol(60),
        FactorField::Turn20 => turn20,
        FactorField::TurnStd20 => turn_std20,
        FactorField::TurnLag7 => slice.iter().rev().nth(7).map(|b| b.turnover).unwrap_or(f64::NAN),
        FactorField::VolumeRatio => {
            if let Some(b) = last {
                let v5 = if slice.len() >= 6 {
                    mean(&slice[slice.len() - 6..slice.len() - 1].iter().map(|x| x.volume).collect::<Vec<_>>())
                } else {
                    0.0
                };
                if v5 > 0.0 { b.volume / v5 } else { f64::NAN }
            } else {
                f64::NAN
            }
        }
        FactorField::Bias5 => bias_n(5),
        FactorField::Bias20 => bias_n(20),
        FactorField::Bias60 => bias_n(60),
        FactorField::PvCorr60 => pv_corr60,
        FactorField::TurnCorr20 => turn_corr20,
        FactorField::Ep => if f.pe > 0.0 { 1.0 / f.pe } else { f64::NAN },
        FactorField::Bp => if f.pb > 0.0 { 1.0 / f.pb } else { f64::NAN },
        FactorField::CashYield => if f.pcf > 0.0 { 1.0 / f.pcf } else { f64::NAN },
        FactorField::Leverage => if f.assets > 0.0 { f.liabilities / f.assets } else { f64::NAN },
        FactorField::ProfitAssets => if f.assets > 0.0 { f.profit_ttm / f.assets } else { f64::NAN },
        FactorField::OcfAssets => if f.assets > 0.0 { f.ocf_ttm / f.assets } else { f64::NAN },
        FactorField::Amount20 => amount20,
        FactorField::ProfitGrowth242 => f.profit_growth242,
        FactorField::OcfGrowth242 => f.ocf_growth242,
        FactorField::PctRank => f64::NAN,
    }
}

/// 筛选/决策需要的附加字段（60日涨幅、20日涨幅、20日高低、量比）。
pub fn snapshot_extras(bars: &[Bar]) -> (f64, f64, f64, f64, f64) {
    let n = bars.len();
    if n < 2 {
        return (0.0, 0.0, 0.0, 0.0, 1.0);
    }
    let last = bars[n - 1].close;
    let ch60 = if n > 60 && bars[n - 61].close > 0.0 {
        last / bars[n - 61].close - 1.0
    } else if bars[0].close > 0.0 {
        last / bars[0].close - 1.0
    } else {
        0.0
    };
    let ch20 = if n > 20 && bars[n - 21].close > 0.0 {
        last / bars[n - 21].close - 1.0
    } else {
        ch60
    };
    let slice = &bars[n.saturating_sub(20)..];
    let h20 = slice.iter().map(|b| b.high).fold(f64::NEG_INFINITY, f64::max);
    let l20 = slice.iter().map(|b| b.low).fold(f64::INFINITY, f64::min);
    let v5 = if n > 5 {
        mean(&bars[n - 6..n - 1].iter().map(|b| b.volume).collect::<Vec<_>>())
    } else {
        0.0
    };
    let vr = if v5 > 0.0 { bars[n - 1].volume / v5 } else { 1.0 };
    (ch60, ch20, h20, l20, vr)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn sample_bars(n: usize) -> Vec<Bar> {
        let mut bars = Vec::new();
        let mut p = 100.0;
        for i in 0..n {
            let drift = (i as f64 * 0.13).sin() * 1.2 + 0.15;
            let open = p;
            let close = (p + drift).max(1.0);
            bars.push(Bar {
                date: format!("2026-01-{:02}", (i % 28) + 1),
                open,
                high: open.max(close) * 1.01,
                low: open.min(close) * 0.99,
                close,
                volume: 1_000_000.0 * (1.0 + (i as f64 * 0.07).sin() * 0.3),
                amount: close * 1_000_000.0,
                turnover: 3.0 + (i as f64 * 0.11).cos(),
                change_pct: drift / open * 100.0,
                amplitude: 0.0,
                volume_ratio: 0.0,
            });
            p = close;
        }
        bars
    }

    #[test]
    fn indicators_are_finite_on_enough_data() {
        let bars = sample_bars(120);
        let closes: Vec<f64> = bars.iter().map(|b| b.close).collect();
        let snap = compute_snapshot(&bars);
        assert!(snap.ma5.is_finite());
        assert!(snap.ma20.is_finite());
        assert!(snap.rsi14.is_finite() && (0.0..=100.0).contains(&snap.rsi14));
        assert!(snap.macd_hist.is_finite());
        assert!(snap.kdj_k.is_finite() && (0.0..=100.0).contains(&snap.kdj_k));
        assert!(snap.boll_upper >= snap.boll_mid);
        assert!(snap.atr14 > 0.0);
        assert!(snap.bbi.is_finite());
        assert!(snap.vwap > 0.0);
        assert!(snap.mfi14.is_finite());
        assert!(snap.adx14.is_finite());
        let b = bbi(&closes);
        assert!(b.last().unwrap().is_finite());
    }

    #[test]
    fn short_data_is_safe() {
        let bars = sample_bars(3);
        let snap = compute_snapshot(&bars);
        assert!(snap.ma20.is_nan());
        let chip = chip_distribution(&bars, 30);
        assert_eq!(chip.histogram.len(), 0);
    }

    #[test]
    fn chip_distribution_sums_to_100() {
        let bars = sample_bars(100);
        let chip = chip_distribution(&bars, 40);
        assert!(chip.histogram.len() == 40);
        let sum: f64 = chip.histogram.iter().map(|(_, w)| w).sum();
        assert!((sum - 100.0).abs() < 0.01);
        assert!(chip.avg_cost > 0.0);
        assert!(chip.cost90_high >= chip.cost90_low);
    }

    #[test]
    fn macd_and_rsi_limits() {
        let closes: Vec<f64> = (0..60).map(|i| 10.0 + i as f64 * 0.1).collect();
        let r = rsi(&closes, 14);
        assert!(r[30] > 90.0);
        let (_, _, hist) = macd(&closes);
        assert!(hist[50] > 0.0);
    }

    #[test]
    fn snapshot_volume_ratio_uses_prior_five_days() {
        let mut bars = sample_bars(6);
        for b in &mut bars[..5] {
            b.volume = 100.0;
        }
        bars[5].volume = 200.0;
        let snap = compute_snapshot(&bars);
        let (_, _, _, _, extras_vr) = snapshot_extras(&bars);
        assert!((snap.volume_ratio5 - 2.0).abs() < 1e-9, "ratio = {}", snap.volume_ratio5);
        assert!((snap.volume_ratio5 - extras_vr).abs() < 1e-9);
        let short = compute_snapshot(&sample_bars(5));
        assert_eq!(short.volume_ratio5, 1.0);

        let mut rolling = sample_bars(7);
        for (bar, volume) in rolling.iter_mut().zip([900.0, 80.0, 90.0, 100.0, 110.0, 120.0, 150.0]) {
            bar.volume = volume;
        }
        assert!((compute_snapshot(&rolling).volume_ratio5 - 1.5).abs() < 1e-9);
    }
}
