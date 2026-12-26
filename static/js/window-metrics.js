function parseDayMs(dateStr) {
    const [y, m, d] = dateStr.split('-').map(Number);
    return Date.UTC(y, m - 1, d);
}

function solveWindowXirr(series, sIdx, eIdx) {
    const first = series[sIdx];
    const last = series[eIdx];
    const t0 = parseDayMs(first.date);
    const tEnd = parseDayMs(last.date);
    const daysTotal = (tEnd - t0) / 86400000;
    if (daysTotal < 1) return 0;

    const flows = [];
    if (first.current_value > 0) flows.push({ yrs: 0, cf: -first.current_value });
    for (let i = sIdx + 1; i <= eIdx; i++) {
        const netFlow = series[i].invested_amount - series[i - 1].invested_amount;
        if (Math.abs(netFlow) > 0.01) {
            flows.push({ yrs: (parseDayMs(series[i].date) - t0) / 31536000000, cf: -netFlow });
        }
    }
    flows.push({ yrs: daysTotal / 365, cf: last.current_value });
    if (flows.length < 2) return 0;

    let rate = 0.12;
    for (let iter = 0; iter < 50; iter++) {
        let npv = 0, dNpv = 0;
        for (const f of flows) {
            const base = Math.max(1 + rate, 0.001);
            const disc = Math.pow(base, f.yrs);
            npv += f.cf / disc;
            if (f.yrs > 0) dNpv -= (f.yrs * f.cf) / (disc * base);
        }
        if (Math.abs(npv) < 1e-4 || Math.abs(dNpv) < 1e-8) break;
        rate = Math.max(-0.999, Math.min(100, rate - npv / dNpv));
    }
    return isFinite(rate) ? rate * 100 : 0;
}

export function computeWindowSummary(series, summary, sIdx, eIdx, isFull) {
    const first = series[sIdx];
    const last = series[eIdx];
    if (isFull) {
        return {
            invested: summary.ending_invested,
            value: summary.ending_value,
            valDelta: null,
            pnl: summary.ending_profit_loss,
            pct: summary.ending_absolute_gain_pct,
            xirr: summary.ending_xirr,
        };
    }
    const netInvested = last.invested_amount - first.invested_amount;
    const pnl = last.profit_loss - first.profit_loss;
    const capitalBase = Math.max(first.current_value + Math.max(netInvested, 0), 1);
    return {
        invested: netInvested,
        value: last.current_value,
        valDelta: last.current_value - first.current_value,
        pnl,
        pct: (pnl / capitalBase) * 100,
        xirr: solveWindowXirr(series, sIdx, eIdx),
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
        const sumCf = (prevB ? prevB.daily_cashflow : 0) + (pt.daily_cashflow || 0);
        buckets.set(key, { ...pt, daily_cashflow: Math.round(sumCf * 100) / 100 });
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

export function enrichSeriesAnalytics(series, hurdlePct = 12) {
    let peakVal = 0;
    let hurdleBal = 0;
    let prevMs = null;
    const rate = (Number(hurdlePct) || 0) / 100;
    return series.map((pt, idx) => {
        if (pt.current_value > peakVal) peakVal = pt.current_value;
        const drawdownPct = peakVal > 1 ? ((pt.current_value - peakVal) / peakVal) * 100 : 0;
        const wealthMultiple = pt.invested_amount > 1 ? pt.current_value / pt.invested_amount : 0;
        const curMs = parseDayMs(pt.date);
        if (idx > 0 && prevMs !== null && hurdleBal > 0) {
            const yrs = Math.max(0, (curMs - prevMs) / 31536000000);
            hurdleBal *= Math.pow(1 + rate, yrs);
        }
        hurdleBal = Math.max(0, hurdleBal - (pt.daily_cashflow || 0));
        prevMs = curMs;
        return { ...pt, drawdownPct, wealthMultiple, hurdleValue: Math.round(hurdleBal * 100) / 100 };
    });
}
