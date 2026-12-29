import { apiFetch, fmtINR, signClass, escHtml, mfLog } from '../core/index.js';

let expandedKey = null;
let drawerRows = [];
let drawerFilter = 'all';

export function getFundDomKey(folio, isin) {
    return `${folio}__${isin}`.replace(/[^a-zA-Z0-9_-]/g, '_');
}

export function isFundExpanded(folio, isin) {
    return expandedKey === `${folio}|${isin}`;
}

function classifyDrawerTx(t) {
    const type = (t.tx_type || '').toLowerCase();
    if (type === 'reversal') return 'reversal';
    if (['purchase', 'sip', 'switch-in', 'gift-in', 'transmission-in'].includes(type)) return 'purchase';
    if (['redemption', 'switch-out', 'gift-out', 'transmission-out'].includes(type)) return 'redemption';
    return 'other';
}

export function setDrawerTxFilter(filter) {
    mfLog.debug('Drawer', `Filter changed -> ${filter}`);
    drawerFilter = filter;
    renderDrawerFilterPills();
    renderDrawerTxList();
}

export function closeFundDrawer() {
    if (expandedKey) mfLog.debug('Drawer', `Collapsed fund drawer (${expandedKey})`);
    expandedKey = null;
    drawerRows = [];
    window.renderHoldings?.();
}

export async function toggleFundExpand(fund) {
    if (!fund) return;
    const key = `${fund.folio}|${fund.isin}`;
    if (expandedKey === key) {
        closeFundDrawer();
        return;
    }
    mfLog.debug('Drawer', `Expanded fund drawer -> ${fund.fund_name} (${key})`);
    expandedKey = key;
    drawerRows = [];
    drawerFilter = 'all';
    window.renderHoldings?.();
    await loadDrawerTransactions(fund.isin, fund.folio);
}
export function renderExpandedFundBody(fund) {
    const avgNav = fund.active_units > 0 ? (fund.amount_invested / fund.active_units) : 0;
    const latestNav = fund.active_units > 0 ? (fund.current_value / fund.active_units) : 0;

    return `<div onclick="event.stopPropagation()" class="mt-3 pt-3 border-t border-border space-y-3 cursor-default">
        <div class="grid grid-cols-2 sm:grid-cols-3 lg:grid-cols-6 gap-2 text-xs">
            <div class="bg-bg border border-border rounded-xl p-2"><span class="text-[10px] text-slate-400 block">Active Units</span><b>${fund.active_units.toFixed(4)}</b></div>
            <div class="bg-bg border border-border rounded-xl p-2"><span class="text-[10px] text-slate-400 block">Avg Buy NAV</span><b>${avgNav > 0 ? '₹' + avgNav.toFixed(2) : '--'}</b></div>
            <div class="bg-bg border border-border rounded-xl p-2"><span class="text-[10px] text-slate-400 block">Latest NAV</span><b>${latestNav > 0 ? '₹' + latestNav.toFixed(2) : '--'}</b></div>
            <div class="bg-bg border border-border rounded-xl p-2"><span class="text-[10px] text-slate-400 block">Realised Gain</span><b class="${signClass(fund.realised_gain)}">${fmtINR(fund.realised_gain)}</b></div>
            <div class="bg-bg border border-border rounded-xl p-2"><span class="text-[10px] text-slate-400 block">Total Gain</span><b class="${signClass(fund.absolute_gain)}">${fmtINR(fund.absolute_gain)}</b></div>
            <div class="bg-bg border border-border rounded-xl p-2 flex items-center justify-center">
                <button type="button" onclick="openChartForIsin('${escHtml(fund.isin)}')"
                    class="w-full py-1.5 px-2 rounded-lg bg-blue-600 hover:bg-blue-500 text-[11px] font-semibold text-white">
                    View on Chart →
                </button>
            </div>
        </div>
        <div class="flex flex-wrap items-center justify-between gap-2">
            <div id="drawerFilterBar" class="flex items-center gap-1 overflow-x-auto no-scrollbar"></div>
            <span id="drawerTxCount" class="text-[11px] text-slate-400">Loading transactions...</span>
        </div>
        <div id="drawerTxList" class="max-h-80 overflow-y-auto space-y-2 text-xs pr-0.5">
            <div class="text-slate-400">Loading transaction history...</div>
        </div>
    </div>`;
}

async function loadDrawerTransactions(isin, folio) {
    const listEl = document.getElementById('drawerTxList');
    const countEl = document.getElementById('drawerTxCount');
    if (!listEl) return;

    const t0 = performance.now();
    const params = new URLSearchParams({ days: '0', isin, folio });
    const res = await apiFetch(`/api/transactions?${params.toString()}`);
    if (!res.ok) {
        const msg = res.status === 403 ? 'Transaction history hidden by portfolio owner.' : 'Failed to load transactions.';
        if (listEl) listEl.innerHTML = `<div class="text-slate-400">${msg}</div>`;
        return;
    }
    drawerRows = await res.json();
    mfLog.debug('Drawer', `Loaded & rendered ${drawerRows.length} transactions for ${isin} (${folio}) in ${(performance.now() - t0).toFixed(1)}ms`);
    renderDrawerFilterPills();
    renderDrawerTxList();
}

function renderDrawerFilterPills() {
    const bar = document.getElementById('drawerFilterBar');
    if (!bar) return;
    const counts = { all: drawerRows.length, purchase: 0, redemption: 0, reversal: 0, other: 0 };
    drawerRows.forEach(t => { counts[classifyDrawerTx(t)]++; });

    const tabs = [
        { id: 'all', label: 'All' },
        { id: 'purchase', label: 'Purchase/SIP' },
        { id: 'redemption', label: 'Redemption' },
        { id: 'reversal', label: 'Reversal/Failed' },
        { id: 'other', label: 'Other' },
    ].filter(tab => tab.id === 'all' || counts[tab.id] > 0);

    bar.innerHTML = tabs.map(tab => {
        const active = drawerFilter === tab.id;
        const cls = active ? 'bg-blue-600 text-white border-blue-500' : 'bg-bg text-slate-400 border-border hover:text-white';
        return `<button type="button" onclick="setDrawerTxFilter('${tab.id}')"
            class="px-2.5 py-1 rounded-lg border text-[11px] font-medium whitespace-nowrap transition ${cls}">
            ${tab.label} <span class="opacity-75">(${counts[tab.id]})</span>
        </button>`;
    }).join('');
}

function renderDrawerTxList() {
    const listEl = document.getElementById('drawerTxList');
    const countEl = document.getElementById('drawerTxCount');
    if (!listEl) return;
    const filtered = drawerFilter === 'all' ? drawerRows : drawerRows.filter(t => classifyDrawerTx(t) === drawerFilter);
    if (countEl) countEl.textContent = `Showing ${filtered.length} of ${drawerRows.length}`;
    if (filtered.length === 0) {
        listEl.innerHTML = `<div class="text-slate-400">No transactions match this filter.</div>`;
        return;
    }

    listEl.innerHTML = filtered.map(t => {
        const kind = classifyDrawerTx(t);
        const isRev = kind === 'reversal';
        const badge = isRev ? 'bg-red-500/20 text-red-300'
            : (kind === 'redemption' ? 'bg-amber-500/20 text-amber-300' : 'bg-blue-500/20 text-blue-300');
        const hasTax = (t.stamp_duty || 0) > 0 || (t.stt || 0) > 0;
        const detailMeta = [
            t.description ? `<span>${escHtml(t.description)}</span>` : '',
            t.stamp_duty > 0 ? `<span class="text-rose-400">Stamp: ₹${t.stamp_duty.toFixed(2)}</span>` : '',
            t.stt > 0 ? `<span class="text-rose-400">STT: ₹${t.stt.toFixed(2)}</span>` : '',
            hasTax ? `<span class="text-slate-300">After-Tax: ${fmtINR(Math.abs(t.net_amount))}</span>` : '',
        ].filter(Boolean).join(' • ');
        return `<div class="bg-bg border border-border rounded-xl p-2.5 space-y-1 ${isRev ? 'opacity-75 border-red-500/30' : ''}">
            <div class="flex items-center justify-between gap-2">
                <div class="flex items-center gap-1.5">
                    <span class="font-semibold text-slate-200">${escHtml(t.tx_date)}</span>
                    <span class="px-1.5 py-0.5 rounded text-[10px] font-semibold ${badge}">${escHtml(t.tx_type)}</span>
                </div>
                <span class="font-bold ${kind === 'redemption' ? 'text-amber-300' : 'text-slate-100'}">${fmtINR(Math.abs(t.gross_amount))}</span>
            </div>
            <div class="flex flex-wrap items-center justify-between gap-1.5 text-[11px] text-slate-400">
                <span>Units: <b class="text-slate-200">${t.units.toFixed(4)}</b> @ ₹${t.nav.toFixed(4)}</span>
                <span class="flex flex-wrap items-center gap-1.5">${detailMeta}</span>
            </div>
        </div>`;
    }).join('');
}
