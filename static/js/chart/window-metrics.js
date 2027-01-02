function parseDayMs(dateStr) {
    const [y, m, d] = dateStr.split('-').map(Number);
    return Date.UTC(y, m - 1, d);
}

const dayMs = (pt) => pt._ms ?? (pt._ms = parseDayMs(pt.date));

function solveWindowReturn(series, summary, sIdx, eIdx) {
    const first = series[sIdx];
    const last = series[eIdx];
    const daysTotal = (dayMs(last) - dayMs(first)) / 86400000;
    if (daysTotal < 1) return { ratePct: 0, isAnnualized: last.is_annualized !== false };

    const retMode = summary?.short_horizon_return_mode || 'simple_under_1y';
    const zoomMode = summary?.zoom_return_mode || 'keep_portfolio_mode';
    const thresh = retMode === 'simple_under_30d' ? 30 : (retMode === 'always_xirr' ? 0 : 365);
    const useSimple = zoomMode === 'apply_window_threshold'
        ? (thresh > 0 && daysTotal < thresh)
        : (last.is_annualized === false);

    const flows = [];
    if (first.current_value > 0) flows.push({ days: 0, ext: first.current_value });
    for (let i = sIdx + 1; i <= eIdx; i++) {
        const netFlow = series[i].invested_amount - series[i - 1].invested_amount;
        if (Math.abs(netFlow) > 0.01) flows.push({ days: (dayMs(series[i]) - dayMs(first)) / 86400000, ext: netFlow });
    }
    if (useSimple) {
        let netExt = 0, weightedCap = 0;
        for (const f of flows) {
            netExt += f.ext;
            weightedCap += f.ext * Math.max(0, Math.min(1, (daysTotal - f.days) / daysTotal));
        }
        const denom = weightedCap > 1 ? weightedCap : Math.abs(netExt);
        return { ratePct: denom > 1 ? ((last.current_value - netExt) / denom) * 100 : 0, isAnnualized: false };
    }
    const xFlows = flows.map(f => ({ yrs: f.days / 365, cf: -f.ext }));
    xFlows.push({ yrs: daysTotal / 365, cf: last.current_value });
    if (xFlows.length < 2) return { ratePct: 0, isAnnualized: true };
    let rate = 0.12;
    for (let iter = 0; iter < 50; iter++) {
        let npv = 0, dNpv = 0;
        for (const f of xFlows) {
            const base = Math.max(1 + rate, 0.001);
            const disc = Math.pow(base, f.yrs);
            npv += f.cf / disc;
            if (f.yrs > 0) dNpv -= (f.yrs * f.cf) / (disc * base);
        }
        if (Math.abs(npv) < 1e-4 || Math.abs(dNpv) < 1e-8) break;
        rate = Math.max(-0.999, Math.min(100, rate - npv / dNpv));
    }
    return { ratePct: isFinite(rate) ? Math.max(-500, Math.min(500, rate * 100)) : 0, isAnnualized: true };
}

export function computeWindowSummary(series, summary, sIdx, eIdx, isFull, basisMode = 'portfolio') {
    const useTax = basisMode === 'portfolio_tax';
    const invOf = (p) => useTax ? (p.tax_cost_basis ?? p.invested_amount) : p.invested_amount;
    const first = series[sIdx];
    const last = series[eIdx];
    if (isFull) {
        const endInv = useTax ? (summary.ending_tax_cost_basis ?? summary.ending_invested) : summary.ending_invested;
        const endPnl = summary.ending_value - endInv;
        return {
            invested: endInv,
            value: summary.ending_value,
            valDelta: null,
            pnl: endPnl,
            pct: endInv > 1 ? (endPnl / endInv) * 100 : summary.ending_absolute_gain_pct,
            xirr: summary.ending_xirr,
            isAnnualized: summary.ending_is_annualized !== false,
        };
    }
    const netInvested = invOf(last) - invOf(first);
    const pnl = (last.current_value - invOf(last)) - (first.current_value - invOf(first));
    const capitalBase = Math.max(first.current_value + Math.max(netInvested, 0), 1);
    const win = solveWindowReturn(series, summary, sIdx, eIdx);
    return {
        invested: netInvested,
        value: last.current_value,
        valDelta: last.current_value - first.current_value,
        pnl,
        pct: (pnl / capitalBase) * 100,
        xirr: win.ratePct,
        isAnnualized: win.isAnnualized,
    };
}

export function aggregateSeriesByInterval(series, interval) {
    if (!['quarterly', 'half_yearly', 'annual'].includes(interval) || !series.length) return series;
    const buckets = new Map();
    for (const pt of series) {
        const [y, mStr] = pt.date.split('-');
        const m = Number(mStr);
        const key = interval === 'annual' ? y
            : interval === 'half_yearly' ? `${y}-H${m <= 6 ? 1 : 2}`
            : `${y}-Q${Math.ceil(m / 3)}`;
        const prevB = buckets.get(key);
        const cf = pt.daily_cashflow || 0;
        const sumCf = (prevB ? prevB.daily_cashflow : 0) + cf;
        const sumBuy = (prevB ? prevB.buyFlow : 0) + (cf < 0 ? -cf : 0);
        const sumSell = (prevB ? prevB.sellFlow : 0) + (cf > 0 ? cf : 0);
        buckets.set(key, { ...pt, daily_cashflow: Math.round(sumCf * 100) / 100, buyFlow: Math.round(sumBuy * 100) / 100, sellFlow: Math.round(sumSell * 100) / 100 });
    }
    const grouped = Array.from(buckets.values());
    return grouped.map((pt, idx) => {
        if (idx === 0) return { ...pt };
        const prev = grouped[idx - 1];
        const netFlow = pt.invested_amount - prev.invested_amount;
        const chg = (pt.current_value - prev.current_value) - netFlow;
        const chgPct = prev.current_value > 1 ? (chg / prev.current_value) * 100 : 0;
        return { ...pt, daily_change: chg, daily_change_pct: chgPct };
    });
}

export function enrichSeriesAnalytics(series, hurdlePct = 0) {
    let peakVal = 0;
    let hurdleBal = 0;
    let prevMs = null;
    const rate = (Number(hurdlePct) || 0) / 100;
    return series.map((pt, idx) => {
        if (pt.current_value > peakVal) peakVal = pt.current_value;
        const drawdownPct = peakVal > 1 ? ((pt.current_value - peakVal) / peakVal) * 100 : 0;
        const wealthMultiple = pt.invested_amount > 1 ? pt.current_value / pt.invested_amount : 0;
        const curMs = dayMs(pt);
        if (idx === 0) {
            hurdleBal = Math.max(pt.current_value || 0, pt.invested_amount || 0, -(pt.daily_cashflow || 0), 0);
        } else {
            if (prevMs !== null && hurdleBal > 0) {
                const yrs = Math.max(0, (curMs - prevMs) / 31536000000);
                hurdleBal *= Math.pow(1 + rate, yrs);
            }
            hurdleBal = Math.max(0, hurdleBal - (pt.daily_cashflow || 0));
        }
        prevMs = curMs;
        const buyFlow = pt.buyFlow ?? (pt.daily_cashflow < 0 ? -pt.daily_cashflow : 0);
        const sellFlow = pt.sellFlow ?? (pt.daily_cashflow > 0 ? pt.daily_cashflow : 0);
        return { ...pt, _ms: curMs, buyFlow, sellFlow, drawdownPct, wealthMultiple, hurdleValue: Math.round(hurdleBal * 100) / 100 };
    });
}

export function estimateQuadraticTrendCagr(series, fallbackRate) {
    if (!series || series.length < 3) return fallbackRate;
    const t0 = parseDayMs(series[0].date);
    const pts = [];
    let twr = 1.0;
    for (let i = 0; i < series.length; i++) {
        const cur = series[i];
        if (i > 0) {
            const prev = series[i - 1];
            const netFlow = cur.invested_amount - prev.invested_amount;
            if (prev.current_value > 1 && cur.current_value > 1) {
                const step = (cur.current_value - netFlow) / prev.current_value;
                if (step > 0.2 && step < 5) twr *= step;
            }
        }
        if (cur.current_value > 1) {
            pts.push({ t: (parseDayMs(cur.date) - t0) / 31536000000, y: Math.log(Math.max(twr, 1e-4)) });
        }
    }
    const spanT = pts.length > 1 ? pts[pts.length - 1].t : 0;
    if (pts.length < 3 || spanT < 0.05) return fallbackRate;
    let s0 = pts.length, s1 = 0, s2 = 0, s3 = 0, s4 = 0, sy0 = 0, sy1 = 0, sy2 = 0;
    for (const { t, y } of pts) {
        const t2 = t * t;
        s1 += t; s2 += t2; s3 += t2 * t; s4 += t2 * t2;
        sy0 += y; sy1 += t * y; sy2 += t2 * y;
    }
    const m = [[s0, s1, s2, sy0], [s1, s2, s3, sy1], [s2, s3, s4, sy2]];
    for (let col = 0; col < 3; col++) {
        let piv = col;
        for (let r = col + 1; r < 3; r++) if (Math.abs(m[r][col]) > Math.abs(m[piv][col])) piv = r;
        [m[col], m[piv]] = [m[piv], m[col]];
        if (Math.abs(m[col][col]) < 1e-12) return fallbackRate;
        for (let r = col + 1; r < 3; r++) {
            const f = m[r][col] / m[col][col];
            for (let c = col; c <= 3; c++) m[r][c] -= f * m[col][c];
        }
    }
    const c2 = m[2][3] / m[2][2];
    const c1 = (m[1][3] - m[1][2] * c2) / m[1][1];
    const c0 = (m[0][3] - m[0][1] * c1 - m[0][2] * c2) / m[0][0];
    const logEnd = (c0 + c1 * spanT + c2 * spanT * spanT) - c0;
    const cagr = (Math.exp(logEnd / spanT) - 1) * 100;
    if (!isFinite(cagr)) return fallbackRate;
    return Math.round(Math.max(1, Math.min(50, cagr)) * 2) / 2;
}

function bucketKeyForDate(idxOffset, ptsPerBucket) {
    return Math.floor(idxOffset / ptsPerBucket);
}

export function buildVolumeBubbleBuckets(series, yValues, { sIdx = 0, eIdx = series.length - 1, plotWidth = 600, mode = 'net' } = {}) {
    if (!series.length) return [];
    const lo = Math.max(0, Math.min(sIdx, series.length - 1));
    const hi = Math.max(lo, Math.min(eIdx, series.length - 1));
    const spanPts = Math.max(hi - lo + 1, 1);
    const targetBuckets = Math.max(8, Math.floor(plotWidth / 18));
    const ptsPerBucket = Math.max(1, spanPts / targetBuckets);

    const cluster = (filterKind) => {
        const map = new Map();
        for (let i = lo; i <= hi; i++) {
            const p = series[i];
            const cf = p.daily_cashflow || 0;
            const buy = p.buyFlow ?? (cf < 0 ? -cf : 0);
            const sell = p.sellFlow ?? (cf > 0 ? cf : 0);
            const amt = filterKind === 'buy' ? buy : (filterKind === 'sell' ? sell : Math.abs(buy - sell));
            if (amt <= 0.01 && !(filterKind === 'net' && (buy > 0.01 || sell > 0.01))) continue;
            const key = bucketKeyForDate(i - lo, ptsPerBucket);
            const wNew = filterKind === 'buy' ? buy : (filterKind === 'sell' ? sell : (buy + sell));
            const cur = map.get(key);
            if (cur) {
                const wTot = cur.weight + wNew;
                cur.weightedIdx = wTot > 0 ? (cur.weightedIdx * cur.weight + i * wNew) / wTot : i;
                cur.weightedY = wTot > 0 ? (cur.weightedY * cur.weight + yValues[i] * wNew) / wTot : yValues[i];
                cur.weight = wTot;
                cur.endDate = p.date;
                cur.buy += buy;
                cur.sell += sell;
                cur.count += 1;
            } else {
                map.set(key, { startDate: p.date, endDate: p.date, weightedIdx: i, weightedY: yValues[i], weight: wNew, buy, sell, count: 1, kind: filterKind });
            }
        }
        return Array.from(map.values()).map(b => {
            const net = b.buy - b.sell;
            const val = b.kind === 'buy' ? b.buy : (b.kind === 'sell' ? b.sell : Math.abs(net));
            const dir = b.kind === 'buy' ? 'buy' : (b.kind === 'sell' ? 'sell' : (net >= 0 ? 'buy' : 'sell'));
            return { ...b, idx: Math.round(b.weightedIdx), y: b.weightedY, value: val, net, dir, mixed: b.kind === 'net' && b.buy > 0.01 && b.sell > 0.01 };
        });
    };
    return mode === 'split' ? [...cluster('buy'), ...cluster('sell')] : cluster('net');
}
