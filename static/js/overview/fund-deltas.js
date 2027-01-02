import { apiFetch, fmtINRWhole, signClass, state } from '../core/index.js';

const deltaCache = new Map();
const cacheKeyFor = (isin) => `${state.viewingOwner || 'self'}|${isin}`;
let kpiSlots = [];
let kpiIdx = 0;
let kpiTimer = null;
let kpiPaused = false;

function calcWindowDelta(series, daysBack) {
    if (!series || series.length < 2) return null;
    const last = series[series.length - 1];
    const targetMs = Date.parse(last.date) - daysBack * 86400000;

    let baseIdx = 0;
    for (let i = series.length - 2; i >= 0; i--) {
        baseIdx = i;
        if (Date.parse(series[i].date) <= targetMs) break;
    }
    const base = series[baseIdx];
    const netFlow = last.invested_amount - base.invested_amount;
    const gain = (last.current_value - base.current_value) - netFlow;
    const denom = base.current_value + Math.max(netFlow, 0);
    return denom > 1 ? { gain, pct: (gain / denom) * 100 } : null;
}

export function clearFundDeltaCache() {
    deltaCache.clear();
}

export function getFundDeltas(isin) {
    return deltaCache.get(cacheKeyFor(isin)) || { w1: null, m1: null };
}

export async function hydrateFundDeltas(activeFunds, onComplete) {
    const missing = activeFunds.filter(f => f.is_active && !deltaCache.has(cacheKeyFor(f.isin)));
    if (missing.length === 0) return;

    await Promise.all(missing.map(async (f) => {
        const key = cacheKeyFor(f.isin);
        try {
            const res = await apiFetch(`/api/portfolio-history?period=1M&interval=daily&isin=${encodeURIComponent(f.isin)}`);
            if (!res.ok) return;
            const data = await res.json();
            const s = data.series || [];
            deltaCache.set(key, {
                w1: calcWindowDelta(s, 7),
                m1: calcWindowDelta(s, 30),
            });
        } catch { }
    }));

    if (onComplete) onComplete();
}

function renderActiveKpiSlot() {
    const el = document.getElementById('kpiToday');
    if (!el || !kpiSlots.length) return;
    const item = kpiSlots[kpiIdx % kpiSlots.length];
    const dots = kpiSlots.map((_, i) =>
        `<span class="inline-block w-1 h-1 rounded-full ${i === kpiIdx ? 'bg-blue-400' : 'bg-slate-600'}"></span>`
    ).join('');
    if (!item.ready) {
        el.className = 'text-xs mt-1 text-slate-400 flex items-center justify-between gap-1.5 cursor-pointer select-none';
        el.innerHTML = `<span>${item.label}: Loading...</span><span class="inline-flex items-center gap-0.5">${dots}</span>`;
        return;
    }
    el.className = `text-xs mt-1 ${signClass(item.gain)} flex items-center justify-between gap-1.5 cursor-pointer select-none`;
    el.innerHTML = `<span>${item.label}: ${fmtINRWhole(item.gain)} (${item.pct.toFixed(2)}%)</span><span class="inline-flex items-center gap-0.5 shrink-0">${dots}</span>`;
}

export function cycleKpiDelta() {
    if (!kpiSlots.length) return;
    kpiIdx = (kpiIdx + 1) % kpiSlots.length;
    renderActiveKpiSlot();
}

export async function startKpiDeltaRotator(d1Gain, d1Pct) {
    kpiSlots = [
        { label: '1D', gain: d1Gain, pct: d1Pct, ready: true },
        { label: '1W', gain: 0, pct: 0, ready: false },
        { label: '1M', gain: 0, pct: 0, ready: false },
    ];
    kpiIdx = 0;
    renderActiveKpiSlot();

    if (!kpiTimer) {
        kpiTimer = setInterval(() => {
            const overviewHidden = document.getElementById('section-overview')?.classList.contains('hidden');
            if (!kpiPaused && !overviewHidden && document.getElementById('kpiToday')) cycleKpiDelta();
        }, 3500);
    }

    try {
        const res = await apiFetch('/api/portfolio-history?period=1M&interval=daily');
        if (!res.ok) return;
        const data = await res.json();
        const s = data.series || [];
        const w1 = calcWindowDelta(s, 7);
        const m1 = calcWindowDelta(s, 30);
        if (w1) kpiSlots[1] = { label: '1W', gain: w1.gain, pct: w1.pct, ready: true };
        if (m1) kpiSlots[2] = { label: '1M', gain: m1.gain, pct: m1.pct, ready: true };
        renderActiveKpiSlot();
    } catch { }
}
