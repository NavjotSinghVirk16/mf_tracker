import { apiFetch, fmtINR, escHtml } from './api.js';

let txRows = [];
let txDays = '30';
let txTypeFilter = 'all';

function classifyTx(t) {
    const type = (t.tx_type || '').toLowerCase();
    const desc = (t.description || '').toLowerCase();
    const revWords = ['reversal', 'reversed', 'bounced', 'dishonour', 'rejected', 'credit not received', 'payment not received', 'not realised', 'not realized', 'insufficient fund', 'ecs return', 'nach return', 'failed'];
    if (type === 'reversal' || revWords.some(w => desc.includes(w))) return 'reversal';
    if (['purchase', 'sip', 'switch-in', 'gift-in', 'transmission-in'].includes(type)) return 'purchase';
    if (['redemption', 'switch-out', 'gift-out', 'transmission-out'].includes(type)) return 'redemption';
    return 'other';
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
    } else {
        params.set('days', txDays);
    }

    const res = await apiFetch(`/api/transactions?${params.toString()}`);
    if (!res.ok) return;
    txRows = await res.json();
    renderTransactionsExplorer();
}
export function renderTransactionsExplorer() {
    const listEl = document.getElementById('txExplorerList');
    const countEl = document.getElementById('txExplorerCount');
    if (!listEl) return;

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
        else if (k === 'redemption') sold += Math.abs(t.net_amount);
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

    listEl.innerHTML = filtered.map(t => {
        const kind = classifyTx(t);
        const isRev = kind === 'reversal';
        const badge = isRev ? 'bg-red-500/20 text-red-300' : (kind === 'redemption' ? 'bg-amber-500/20 text-amber-300' : 'bg-blue-500/20 text-blue-300');
        const feeTxt = [t.stamp_duty > 0 ? `Stamp ₹${t.stamp_duty.toFixed(2)}` : '', t.stt > 0 ? `STT ₹${t.stt.toFixed(2)}` : ''].filter(Boolean).join(' • ');
        return `<div class="bg-bg border border-border rounded-xl p-3 text-xs space-y-1.5 ${isRev ? 'opacity-75 border-red-500/30' : ''}">
            <div class="flex flex-wrap items-start justify-between gap-2">
                <div class="min-w-0">
                    <div class="font-semibold text-slate-100 leading-snug">${escHtml(t.fund_name)}</div>
                    <div class="text-[11px] text-slate-400">${escHtml(t.tx_date)} • Folio ${escHtml(t.folio_no)} • ${escHtml(t.isin)}</div>
                </div>
                <div class="flex items-center gap-2 shrink-0">
                    <span class="px-2 py-0.5 rounded text-[10px] font-semibold ${badge}">${escHtml(t.tx_type)}</span>
                    <span class="font-bold text-sm ${kind === 'redemption' ? 'text-amber-300' : 'text-slate-100'}">${fmtINR(Math.abs(t.net_amount))}</span>
                </div>
            </div>
            <div class="flex flex-wrap items-center justify-between gap-2 text-[11px] text-slate-400 pt-1.5 border-t border-border/60">
                <span>Units: <b class="text-slate-200">${t.units.toFixed(4)}</b> @ NAV ₹${t.nav.toFixed(4)}</span>
                <span>${feeTxt || escHtml(t.description)}</span>
            </div>
        </div>`;
    }).join('');
}
