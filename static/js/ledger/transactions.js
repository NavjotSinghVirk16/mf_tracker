import { apiFetch, fmtINR, escHtml, isReadOnlyView } from '../core/index.js';
import { TX_SORT_METRICS, ALPHA_TX_METRICS, sortTxItems, sortTxGroups, buildAmcTxGroups } from './tx-sort.js';
import { setTxCrudRows } from './tx-crud.js';

let txRows = [];
let txDays = 'MTD';
let txTypeFilter = 'all';
let expandedTxKeys = new Set();
let lastRenderedGroupKeys = [];
let txSortDir = 'desc';

function syncTxSortControls() {
    const sel = document.getElementById('txSortSelect');
    if (sel && sel.options.length === 0) {
        sel.innerHTML = TX_SORT_METRICS.map(m => `<option value="${m.value}" class="bg-bg text-slate-100">${escHtml(m.label)}</option>`).join('');
    }
    const metric = sel?.value || 'date';
    const btn = document.getElementById('btnTxSortDir');
    if (btn) btn.textContent = ALPHA_TX_METRICS.has(metric)
        ? (txSortDir === 'asc' ? '↑ A→Z' : '↓ Z→A')
        : (txSortDir === 'desc' ? '↓ High→Low' : '↑ Low→High');
}

export function onTxSortMetricChange() {
    const metric = document.getElementById('txSortSelect')?.value || 'date';
    txSortDir = ALPHA_TX_METRICS.has(metric) ? 'asc' : 'desc';
    syncTxSortControls();
    renderTransactionsExplorer();
}

export function toggleTxSortDir() {
    txSortDir = txSortDir === 'desc' ? 'asc' : 'desc';
    syncTxSortControls();
    renderTransactionsExplorer();
}

export function toggleTxFundGroup(key) {
    if (expandedTxKeys.has(key)) expandedTxKeys.delete(key);
    else expandedTxKeys.add(key);
    renderTransactionsExplorer();
}

export function toggleAllTxFundGroups() {
    const allOpen = lastRenderedGroupKeys.length > 0 && lastRenderedGroupKeys.every(k => expandedTxKeys.has(k));
    if (allOpen) expandedTxKeys.clear();
    else lastRenderedGroupKeys.forEach(k => expandedTxKeys.add(k));
    renderTransactionsExplorer();
}
function classifyTx(t) {
    const type = (t.tx_type || '').toLowerCase();
    if (type === 'reversal') return 'reversal';
    if (['purchase', 'sip', 'switch-in', 'gift-in', 'transmission-in'].includes(type)) return 'purchase';
    if (['redemption', 'switch-out', 'gift-out', 'transmission-out'].includes(type)) return 'redemption';
    return 'other';
}

function resolvePresetStartDate(preset) {
    const now = new Date();
    const y = now.getFullYear(), m = now.getMonth(), d = now.getDate();
    const iso = (dt) => `${dt.getFullYear()}-${String(dt.getMonth() + 1).padStart(2, '0')}-${String(dt.getDate()).padStart(2, '0')}`;
    if (preset === '1W') return iso(new Date(y, m, d - ((now.getDay() + 6) % 7)));
    if (preset === 'MTD') return iso(new Date(y, m, 1));
    if (preset === 'QTD') return iso(new Date(y, Math.floor(m / 3) * 3, 1));
    if (preset === 'YTD') return iso(new Date(y, 0, 1));
    return null;
}

export function setTxPeriod(days) {
    txDays = days;
    document.getElementById('txFromDate').value = '';
    document.getElementById('txToDate').value = '';
    document.querySelectorAll('.tx-day-btn').forEach(b => {
        b.className = b.dataset.days === days
            ? 'tx-day-btn px-2 py-1 rounded-lg text-[11px] font-semibold bg-blue-600 text-white'
            : 'tx-day-btn px-2 py-1 rounded-lg text-[11px] font-semibold text-slate-400 hover:text-white';
    });
    loadTransactionsExplorer();
}

export function setTxTypeFilter(type) {
    txTypeFilter = type;
    renderTransactionsExplorer();
}

export async function loadTransactionsExplorer() {
    const from = document.getElementById('txFromDate')?.value || '';
    const to = document.getElementById('txToDate')?.value || '';
    const params = new URLSearchParams();
    if (from || to) {
        if (from) params.set('from', from);
        if (to) params.set('to', to);
    } else if (txDays !== null) {
        const presetFrom = resolvePresetStartDate(String(txDays));
        if (presetFrom) params.set('from', presetFrom);
        else params.set('days', txDays);
    }

    const res = await apiFetch(`/api/transactions?${params.toString()}`);
    if (!res.ok) return;
    txRows = await res.json();
    setTxCrudRows(txRows);
    renderTransactionsExplorer();
}
export function renderTransactionsExplorer() {
    syncTxSortControls();
    const listEl = document.getElementById('txExplorerList');
    const countEl = document.getElementById('txExplorerCount');
    if (!listEl) return;

    const ro = isReadOnlyView();
    document.querySelector('button[onclick="openTxModal()"]')?.classList.toggle('hidden', ro);
    const sortMetric = document.getElementById('txSortSelect')?.value || 'date';
    const q = (document.getElementById('txSearchInput')?.value || '').trim().toLowerCase();
    const counts = { all: 0, purchase: 0, redemption: 0, reversal: 0, other: 0 };
    const searchMatched = txRows.filter(t => !q || `${t.fund_name} ${t.folio_no} ${t.isin} ${t.tx_type} ${t.description}`.toLowerCase().includes(q));
    searchMatched.forEach(t => { counts.all++; counts[classifyTx(t)]++; });

    const bar = document.getElementById('txTypeFilterBar');
    if (bar) {
        const tabs = [
            { id: 'all', label: 'All' }, { id: 'purchase', label: 'Purchase/SIP' },
            { id: 'redemption', label: 'Redemption' }, { id: 'reversal', label: 'Reversal/Failed' }, { id: 'other', label: 'Other' }
        ].filter(x => x.id === 'all' || counts[x.id] > 0);
        bar.innerHTML = tabs.map(tab => `<button type="button" onclick="setTxTypeFilter('${tab.id}')"
            class="px-2.5 py-1 rounded-lg border text-[11px] font-medium whitespace-nowrap transition ${txTypeFilter === tab.id ? 'bg-blue-600 text-white border-blue-500' : 'bg-bg text-slate-400 border-border hover:text-white'}">
            ${tab.label} <span class="opacity-75">(${counts[tab.id]})</span></button>`).join('');
    }

    const filtered = txTypeFilter === 'all' ? searchMatched : searchMatched.filter(t => classifyTx(t) === txTypeFilter);
    let bought = 0, sold = 0, fees = 0;
    filtered.forEach(t => {
        const k = classifyTx(t);
        if (k === 'purchase') bought += Math.abs(t.gross_amount);
        else if (k === 'redemption') sold += Math.abs(t.gross_amount);
        fees += (t.stamp_duty || 0) + (t.stt || 0);
    });

    document.getElementById('txSummaryGrid').innerHTML = `
        <div class="bg-bg border border-border rounded-xl p-2.5"><span class="text-[10px] text-slate-400 uppercase block">Entries</span><b class="text-sm">${filtered.length}</b></div>
        <div class="bg-bg border border-border rounded-xl p-2.5"><span class="text-[10px] text-slate-400 uppercase block">Purchases / SIP</span><b class="text-sm text-blue-400">${fmtINR(bought)}</b></div>
        <div class="bg-bg border border-border rounded-xl p-2.5"><span class="text-[10px] text-slate-400 uppercase block">Redemptions</span><b class="text-sm text-amber-300">${fmtINR(sold)}</b></div>
        <div class="bg-bg border border-border rounded-xl p-2.5"><span class="text-[10px] text-slate-400 uppercase block">Stamp + STT</span><b class="text-sm text-rose-400">${fmtINR(fees)}</b></div>`;

    if (countEl) countEl.textContent = `Showing ${filtered.length} of ${txRows.length} transactions`;
    if (filtered.length === 0) {
        listEl.innerHTML = `<div class="bg-bg border border-border rounded-xl p-4 text-xs text-slate-400">No transactions matched your filters.</div>`;
        return;
    }
    const renderTxRow = (t, compact) => {
        const kind = classifyTx(t);
        const isRev = kind === 'reversal';
        const badge = isRev ? 'bg-red-500/20 text-red-300' : (kind === 'redemption' ? 'bg-amber-500/20 text-amber-300' : 'bg-blue-500/20 text-blue-300');
        const hasTax = (t.stamp_duty || 0) > 0 || (t.stt || 0) > 0;
        const detailMeta = [
            t.description ? `<span>${escHtml(t.description)}</span>` : '',
            t.stamp_duty > 0 ? `<span class="text-rose-400">Stamp: ₹${t.stamp_duty.toFixed(2)}</span>` : '',
            t.stt > 0 ? `<span class="text-rose-400">STT: ₹${t.stt.toFixed(2)}</span>` : '',
            hasTax ? `<span class="text-slate-300">After-Tax: ${fmtINR(Math.abs(t.net_amount))}</span>` : '',
        ].filter(Boolean).join(' • ');
        const titleHtml = compact
            ? `<div class="text-[11px] text-slate-300 font-semibold">${escHtml(t.tx_date)}</div>`
            : `<div class="font-semibold text-slate-100 leading-snug">${escHtml(t.fund_name)}</div><div class="text-[11px] text-slate-400">${escHtml(t.tx_date)} • Folio ${escHtml(t.folio_no)} • ${escHtml(t.isin)}</div>`;
        return `<div class="${compact ? 'bg-card/80' : 'bg-bg'} border border-border rounded-xl p-2.5 text-xs space-y-1 ${isRev ? 'opacity-75 border-red-500/30' : ''}">
            <div class="flex flex-wrap items-center justify-between gap-2">
                <div class="min-w-0">${titleHtml}</div>
                <div class="flex items-center gap-1.5 shrink-0">
                    <span class="px-2 py-0.5 rounded text-[10px] font-semibold ${badge}">${escHtml(t.tx_type)}</span>
                    <span class="font-bold ${kind === 'redemption' ? 'text-amber-300' : 'text-slate-100'}">${fmtINR(Math.abs(t.gross_amount))}</span>
                    ${ro ? '' : `<button type="button" onclick="openTxModal(${t.id})" title="Edit" class="px-1.5 py-0.5 rounded bg-bg hover:bg-cardHover border border-border text-[10px] text-slate-300">✎</button>
                    <button type="button" onclick="deleteTxEntry(${t.id})" title="Delete" class="px-1.5 py-0.5 rounded bg-bg hover:bg-red-950/50 border border-border text-[10px] text-red-400">✕</button>`}
                </div>
            </div>
            <div class="flex flex-wrap items-center justify-between gap-2 text-[11px] text-slate-400 pt-1 border-t border-border/50">
                <span>Units: <b class="text-slate-200">${t.units.toFixed(4)}</b> @ ₹${t.nav.toFixed(4)}</span>
                <span class="flex flex-wrap items-center gap-1.5">${detailMeta}</span>
            </div>
        </div>`;
    };

    const byAmc = Boolean(document.getElementById('txGroupByAmcToggle')?.checked);
    const byFund = Boolean(document.getElementById('txGroupByFundToggle')?.checked);
    const expBtn = document.getElementById('btnTxExpandAll');
    if (expBtn) expBtn.classList.toggle('hidden', !byFund);

    const sortedItems = sortTxItems(filtered, sortMetric, txSortDir);
    if (!byAmc && !byFund) {
        lastRenderedGroupKeys = [];
        listEl.innerHTML = sortedItems.map(t => renderTxRow(t, false)).join('');
        return;
    }

    const groups = new Map();
    for (const t of sortedItems) {
        const key = `${t.folio_no}|${t.isin}`;
        if (!groups.has(key)) groups.set(key, { key, fund_name: t.fund_name, amc: t.amc_name, folio: t.folio_no, isin: t.isin, latestDate: t.tx_date, items: [], inAmt: 0, outAmt: 0, netUnits: 0, totalGross: 0, totalFees: 0, totalStamp: 0, totalStt: 0 });
        const g = groups.get(key);
        g.items.push(t);
        if (t.tx_date > g.latestDate) g.latestDate = t.tx_date;
        const k = classifyTx(t);
        if (k === 'purchase') g.inAmt += Math.abs(t.gross_amount);
        else if (k === 'redemption') g.outAmt += Math.abs(t.gross_amount);
        if (k !== 'reversal') g.netUnits += t.units;
        g.totalGross += Math.abs(t.gross_amount);
        g.totalStamp += t.stamp_duty || 0;
        g.totalStt += t.stt || 0;
        g.totalFees += (t.stamp_duty || 0) + (t.stt || 0);
    }

    const sortedFundGroups = sortTxGroups(Array.from(groups.values()), sortMetric, txSortDir);
    lastRenderedGroupKeys = byFund ? sortedFundGroups.map(g => g.key) : [];
    const allOpen = lastRenderedGroupKeys.length > 0 && lastRenderedGroupKeys.every(k => expandedTxKeys.has(k));
    if (expBtn) expBtn.textContent = allOpen ? '▴ Collapse All' : '▾ Expand All';

    const renderFundCard = (g) => {
        const isOpen = expandedTxKeys.has(g.key);
        const flowBadges = [
            g.inAmt > 0 ? `<span class="text-blue-400">In: <b>${fmtINR(g.inAmt)}</b></span>` : '',
            g.outAmt > 0 ? `<span class="text-amber-300">Out: <b>${fmtINR(g.outAmt)}</b></span>` : '',
        ].filter(Boolean).join(' • ');
        return `<div onclick="toggleTxFundGroup('${escHtml(g.key)}')" role="button" tabindex="0"
            class="bg-bg hover:bg-cardHover border ${isOpen ? 'border-blue-500/60' : 'border-border'} rounded-xl p-2.5 text-xs cursor-pointer transition space-y-2">
            <div class="flex flex-wrap items-center justify-between gap-2">
                <div class="min-w-0">
                    <div class="font-semibold text-slate-100 leading-snug">${escHtml(g.fund_name)}</div>
                    <div class="text-[11px] text-slate-400">Folio ${escHtml(g.folio)} • ${escHtml(g.isin)} • <b>${g.items.length}</b> entr${g.items.length === 1 ? 'y' : 'ies'}</div>
                </div>
                <div class="flex items-center gap-2 shrink-0 text-[11px]">
                    ${flowBadges}
                    <span class="px-1.5 py-0.5 rounded bg-card border border-border font-mono">${g.netUnits >= 0 ? '+' : ''}${g.netUnits.toFixed(3)}u</span>
                    <span class="text-slate-400 text-[10px]">${isOpen ? '▲' : '▼'}</span>
                </div>
            </div>
            ${isOpen ? `<div onclick="event.stopPropagation()" class="pt-2 border-t border-border/70 space-y-1.5 cursor-default">${g.items.map(t => renderTxRow(t, true)).join('')}</div>` : ''}
        </div>`;
    };

    if (!byAmc && byFund) {
        listEl.innerHTML = sortedFundGroups.map(renderFundCard).join('');
        return;
    }

    listEl.innerHTML = buildAmcTxGroups(sortedFundGroups, sortMetric, txSortDir).map(a => {
        const amcFlows = [
            a.inAmt > 0 ? `<span><span class="text-slate-400">In:</span> <b class="text-blue-400">${fmtINR(a.inAmt)}</b></span>` : '',
            a.outAmt > 0 ? `<span><span class="text-amber-300">Out:</span> <b class="text-amber-300">${fmtINR(a.outAmt)}</b></span>` : '',
        ].filter(Boolean).join('');
        const bodyHtml = byFund
            ? a.funds.map(renderFundCard).join('')
            : sortTxItems(a.funds.flatMap(f => f.items), sortMetric, txSortDir).map(t => renderTxRow(t, false)).join('');
        return `<div class="bg-card/50 border border-border rounded-2xl p-2.5 sm:p-3 space-y-2">
            <div class="flex flex-wrap items-center justify-between gap-2 px-1 pb-1.5 border-b border-border/80">
                <div class="flex items-center gap-2"><span class="text-sm font-bold text-blue-300">${escHtml(a.amc)}</span><span class="px-2 py-0.5 rounded-full bg-bg border border-border text-[10px] text-slate-300">${a.funds.length} fund${a.funds.length > 1 ? 's' : ''}</span></div>
                <div class="flex flex-wrap items-center gap-3 text-[11px]">${amcFlows}</div>
            </div>
            <div class="space-y-2">${bodyHtml}</div>
        </div>`;
    }).join('');
}
