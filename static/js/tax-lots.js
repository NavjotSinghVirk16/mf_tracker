import { fmtINR, signClass, escHtml } from './api.js';

let allLots = [];
let termFilter = 'all';
let expandedGroupKey = null;

export function setTaxLotsData(lots) {
    allLots = Array.isArray(lots) ? lots : [];
    expandedGroupKey = null;
    renderTaxLots();
}

export function setTaxLotTermFilter(term) {
    termFilter = term;
    document.querySelectorAll('.lot-term-btn').forEach(btn => {
        const active = btn.dataset.term === term;
        btn.className = active
            ? 'lot-term-btn px-2 py-1 rounded-lg text-[11px] font-semibold bg-blue-600 text-white'
            : 'lot-term-btn px-2 py-1 rounded-lg text-[11px] font-semibold text-slate-400 hover:text-white';
    });
    renderTaxLots();
}

export function toggleTaxLotGroup(key) {
    expandedGroupKey = expandedGroupKey === key ? null : key;
    renderTaxLots();
}

function groupLotsBySale(lots) {
    const map = new Map();
    for (const l of lots) {
        const key = `${l.folio}|${l.isin}|${l.sale_date}|${l.gain_term}`;
        if (!map.has(key)) {
            map.set(key, {
                key, folio: l.folio, isin: l.isin, fund_name: l.fund_name,
                fy: l.financial_year, sale_date: l.sale_date, term: l.gain_term,
                items: [], units: 0, cost: 0, proceeds: 0, gain: 0
            });
        }
        const g = map.get(key);
        g.items.push(l);
        g.units += l.units_sold;
        g.cost += l.cost_of_acquisition;
        g.proceeds += l.net_sale_consideration;
        g.gain += l.capital_gain;
    }
    return Array.from(map.values()).sort((a, b) => b.sale_date.localeCompare(a.sale_date));
}
export function renderTaxLots() {
    const listEl = document.getElementById('taxLotsList');
    const countEl = document.getElementById('taxLotsCount');
    if (!listEl) return;

    const q = (document.getElementById('taxLotSearch')?.value || '').trim().toLowerCase();
    const filtered = allLots.filter(l => {
        if (termFilter !== 'all' && (l.gain_term || '').toUpperCase() !== termFilter) return false;
        if (q && !`${l.fund_name} ${l.folio} ${l.isin} ${l.financial_year}`.toLowerCase().includes(q)) return false;
        return true;
    });

    const groups = groupLotsBySale(filtered);
    if (countEl) countEl.textContent = `${groups.length} sale event${groups.length === 1 ? '' : 's'} (${filtered.length} of ${allLots.length} lots)`;
    if (groups.length === 0) {
        listEl.innerHTML = `<div class="bg-bg border border-border rounded-xl p-3.5 text-xs text-slate-400">No realised FIFO lots for the selected filter.</div>`;
        return;
    }

    listEl.innerHTML = groups.map(g => {
        const isOpen = expandedGroupKey === g.key;
        const isLtcg = (g.term || '').toUpperCase() === 'LTCG';
        const termCls = isLtcg ? 'bg-emerald-500/15 text-emerald-400 border-emerald-500/30' : 'bg-amber-500/15 text-amber-300 border-amber-500/30';
        const rowsHtml = isOpen ? `<div onclick="event.stopPropagation()" class="mt-2 pt-2 border-t border-border/70 overflow-x-auto cursor-default">
            <table class="w-full text-left text-[11px]">
                <thead class="text-slate-400 border-b border-border/60">
                    <tr><th class="py-1 pr-2">Buy Date</th><th class="py-1 px-1.5">Days</th><th class="py-1 px-1.5">Units</th><th class="py-1 px-1.5">Buy→Sell</th><th class="py-1 px-1.5">Cost</th><th class="py-1 pl-1.5 text-right">Gain</th></tr>
                </thead>
                <tbody class="divide-y divide-border/40">${g.items.map(i => `<tr>
                    <td class="py-1 pr-2 font-mono">${escHtml(i.purchase_date)}</td>
                    <td class="py-1 px-1.5 text-slate-400">${i.holding_days}d</td>
                    <td class="py-1 px-1.5">${i.units_sold.toFixed(3)}</td>
                    <td class="py-1 px-1.5 text-slate-300">₹${i.purchase_nav.toFixed(1)}→₹${i.sale_nav.toFixed(1)}</td>
                    <td class="py-1 px-1.5">${fmtINR(i.cost_of_acquisition)}</td>
                    <td class="py-1 pl-1.5 text-right font-semibold ${signClass(i.capital_gain)}">${fmtINR(i.capital_gain)}</td>
                </tr>`).join('')}</tbody>
            </table></div>` : '';

        return `<div onclick="toggleTaxLotGroup('${escHtml(g.key)}')" role="button" tabindex="0"
            class="bg-bg hover:bg-cardHover border ${isOpen ? 'border-blue-500/60' : 'border-border'} rounded-xl p-2.5 text-xs cursor-pointer transition">
            <div class="flex items-center justify-between gap-2">
                <div class="min-w-0">
                    <div class="font-semibold text-slate-100 truncate">${escHtml(g.fund_name)}</div>
                    <div class="text-[11px] text-slate-400">Sold <b>${escHtml(g.sale_date)}</b> • Folio ${escHtml(g.folio)} • <b>${g.items.length} lot${g.items.length > 1 ? 's' : ''}</b></div>
                </div>
                <div class="flex items-center gap-1.5 shrink-0">
                    <span class="px-1.5 py-0.5 rounded border text-[10px] font-bold ${termCls}">${escHtml(g.term)}</span>
                    <span class="font-bold ${signClass(g.gain)}">${fmtINR(g.gain)}</span>
                    <span class="text-slate-400 text-[10px]">${isOpen ? '▲' : '▼'}</span>
                </div>
            </div>${rowsHtml}</div>`;
    }).join('');
}
