import { fmtINR, inrCompact } from '../core/index.js';

const FY_MONTHS = ['Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec', 'Jan', 'Feb', 'Mar'];
const WEEKDAYS = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];
const fyIdx = (m) => (m >= 4 ? m - 4 : m + 8);

function metricVal(pt, leftMetric) {
    if (leftMetric === 'cashflow') return -(pt.daily_cashflow || 0);
    if (leftMetric === 'cum_pnl') return pt.profit_loss || 0;
    if (leftMetric === 'delta_pct') return pt.daily_change_pct || 0;
    return pt.daily_change || 0;
}

function cellColor(val, maxAbs, isCashflow) {
    if (Math.abs(val) < 1e-6) return '#1e293b';
    const t = Math.min(1, Math.pow(Math.abs(val) / Math.max(maxAbs, 1e-6), 0.65));
    const a = (0.28 + 0.68 * t).toFixed(2);
    if (isCashflow) return val > 0 ? `rgba(56, 189, 248, ${a})` : `rgba(244, 114, 182, ${a})`;
    return val > 0 ? `rgba(74, 222, 128, ${a})` : `rgba(248, 113, 113, ${a})`;
}

export function buildCycloneModel(series, period, leftMetric, activeFunds = []) {
    const isCf = leftMetric === 'cashflow';
    if (period === '1D' && activeFunds.length > 0) {
        const angles = activeFunds.map(f => f.fund_name.split('-')[0].trim().slice(0, 14));
        const rings = ['Weight %', '1D Gain'];
        const totVal = activeFunds.reduce((s, f) => s + (f.current_value || 0), 0) || 1;
        const cells = [];
        activeFunds.forEach((f, aIdx) => {
            const wt = ((f.current_value || 0) / totVal) * 100;
            const d1 = leftMetric === 'delta_pct' ? (f.todays_change_pct_of_total || 0) : (f.todays_gain || 0);
            cells.push({ aIdx, rIdx: 0, val: wt, isCf: false, drill: null, meta: { title: f.fund_name, sub: `Invested: ${fmtINR(f.amount_invested)}`, val: f.current_value, pnl: f.unrealised_gain, pct: f.unrealised_gain_pct, delta: wt, isPct: true, cf: 0, xirr: f.xirr } });
            cells.push({ aIdx, rIdx: 1, val: d1, isCf: false, drill: null, meta: { title: f.fund_name, sub: `ISIN: ${f.isin}`, val: f.current_value, pnl: f.unrealised_gain, pct: f.unrealised_gain_pct, delta: d1, isPct: leftMetric === 'delta_pct', cf: 0, xirr: f.xirr } });
        });
        return { angles, rings, cells, modeLabel: '1D Fund Radar' };
    }
    let angles = [], ringSet = new Set(), buckets = new Map();
    if (period === '1W') {
        angles = WEEKDAYS;
        series.forEach(pt => {
            const [y, m, d] = pt.date.split('-').map(Number);
            const dt = new Date(Date.UTC(y, m - 1, d));
            const aIdx = (dt.getUTCDay() + 6) % 7;
            const wk = `${y}-W${String(Math.ceil((((dt - Date.UTC(y, 0, 1)) / 86400000) + 1) / 7)).padStart(2, '0')}`;
            ringSet.add(wk);
            buckets.set(`${wk}|${aIdx}`, { pt, sum: (buckets.get(`${wk}|${aIdx}`)?.sum || 0) + metricVal(pt, leftMetric), drill: { period: '1D' } });
        });
    } else if (period === '1M') {
        angles = Array.from({ length: 31 }, (_, i) => String(i + 1));
        series.forEach(pt => {
            const [y, m, d] = pt.date.split('-').map(Number);
            const rKey = `${y}-${String(m).padStart(2, '0')}`;
            ringSet.add(rKey);
            buckets.set(`${rKey}|${d - 1}`, { pt, sum: (buckets.get(`${rKey}|${d - 1}`)?.sum || 0) + metricVal(pt, leftMetric), drill: { period: '1D' } });
        });
    } else if (period === '3M' || period === '6M') {
        const span = period === '3M' ? 13 : 26;
        angles = Array.from({ length: span }, (_, i) => `W${i + 1}`);
        const step = Math.max(1, Math.ceil(series.length / span));
        series.forEach((pt, idx) => {
            const aIdx = Math.min(span - 1, Math.floor(idx / step));
            const rKey = pt.quarter;
            ringSet.add(rKey);
            const cur = buckets.get(`${rKey}|${aIdx}`);
            buckets.set(`${rKey}|${aIdx}`, { pt, sum: (cur?.sum || 0) + metricVal(pt, leftMetric), drill: { period: '1M', from: pt.date } });
        });
    } else if (period === '1Y') {
        angles = FY_MONTHS;
        ['Wk 1', 'Wk 2', 'Wk 3', 'Wk 4+'].forEach(w => ringSet.add(w));
        series.forEach(pt => {
            const [, m, d] = pt.date.split('-').map(Number);
            const rKey = d <= 7 ? 'Wk 1' : d <= 14 ? 'Wk 2' : d <= 21 ? 'Wk 3' : 'Wk 4+';
            const aIdx = fyIdx(m);
            const cur = buckets.get(`${rKey}|${aIdx}`);
            buckets.set(`${rKey}|${aIdx}`, { pt, sum: (cur?.sum || 0) + metricVal(pt, leftMetric), drill: { period: '1M', from: pt.date } });
        });
    } else {
        angles = FY_MONTHS;
        series.forEach(pt => {
            const [, m] = pt.date.split('-').map(Number);
            const rKey = `FY ${pt.fy}`;
            ringSet.add(rKey);
            const aIdx = fyIdx(m);
            const cur = buckets.get(`${rKey}|${aIdx}`);
            buckets.set(`${rKey}|${aIdx}`, { pt, sum: (cur?.sum || 0) + metricVal(pt, leftMetric), drill: { period: '1Y', fy: pt.fy } });
        });
    }
    const rings = Array.from(ringSet);
    const cells = [];
    rings.forEach((rKey, rIdx) => {
        angles.forEach((aLbl, aIdx) => {
            const entry = buckets.get(`${rKey}|${aIdx}`);
            if (!entry) return;
            const { pt, sum, drill } = entry;
            const val = leftMetric === 'cum_pnl' ? pt.profit_loss : sum;
            cells.push({ aIdx, rIdx, val, isCf, drill, meta: { title: `${aLbl} • ${rKey}`, sub: pt.date, val: pt.current_value, pnl: pt.profit_loss, pct: pt.absolute_gain_pct, delta: val, isPct: leftMetric === 'delta_pct', cf: -(pt.daily_cashflow || 0), xirr: pt.xirr } });
        });
    });
    return { angles, rings, cells, modeLabel: `${period} Cyclone` };
}

export function buildCycloneOption(series, { period, leftMetric, deltaLabel, activeFunds }) {
    const model = buildCycloneModel(series, period, leftMetric, activeFunds);
    const maxAbs = model.cells.reduce((m, c) => Math.max(m, Math.abs(c.val)), 1e-6);
    const data = model.cells.map(c => ({
        value: [c.rIdx, c.aIdx, c.val],
        drill: c.drill,
        meta: c.meta,
        itemStyle: { color: cellColor(c.val, maxAbs, c.isCf), borderColor: '#0f1117', borderWidth: 1.5 }
    }));
    return {
        backgroundColor: 'transparent',
        animation: true,
        animationDuration: 600,
        animationDurationUpdate: 600,
        animationEasingUpdate: 'cubicInOut',
        polar: { center: ['50%', '53%'], radius: ['16%', '84%'] },
        angleAxis: { type: 'category', data: model.angles, startAngle: 90, clockwise: true, axisLine: { lineStyle: { color: '#2a2f3d' } }, axisLabel: { color: '#cbd5e1', fontSize: 10, margin: 8 } },
        radiusAxis: { type: 'category', data: model.rings, axisLine: { show: false }, axisTick: { show: false }, axisLabel: { color: '#94a3b8', fontSize: 9, rotate: 20 } },
        tooltip: {
            backgroundColor: '#181b23', borderColor: '#2a2f3d', textStyle: { color: '#e6e9ef', fontSize: 12 },
            formatter: (p) => {
                const m = p.data?.meta;
                if (!m) return '';
                const dFmt = m.isPct ? `${m.delta.toFixed(2)}%` : fmtINR(m.delta);
                return `<div style="font-weight:700;margin-bottom:4px">${m.title} <span style="color:#94a3b8">(${m.sub})</span></div>
                  <div>${deltaLabel}: <b style="color:${m.delta >= 0 ? '#4ade80' : '#f87171'}">${dFmt}</b></div>
                  <div>Value: <b style="color:#facc15">${fmtINR(m.val)}</b> • P&amp;L: <b style="color:${m.pnl >= 0 ? '#4ade80' : '#f87171'}">${fmtINR(m.pnl)} (${m.pct.toFixed(1)}%)</b></div>
                  <div>Net Flow: <b>${inrCompact.format(m.cf)}</b> • XIRR: <b>${m.xirr.toFixed(2)}%</b></div>
                  ${p.data?.drill ? '<div style="color:#60a5fa;font-size:10px;margin-top:3px">Click sector to zoom in →</div>' : ''}`;
            }
        },
        series: [{ id: 'cyclone_polar', type: 'bar', coordinateSystem: 'polar', universalTransition: true, data, barWidth: '94%', barCategoryGap: '4%' }]
    };
}
