import { fmtINR, inrCompact, signClass, escHtml } from '../core/index.js';
import { detectFundHouse } from '../overview/index.js';

let allLots = [];
let termFilter = 'all';
let expandedKeys = new Set();
let lastFundGroupKeys = [];
let taxLotSortDir = 'desc';

function syncTaxSortBtn() {
    const metric = document.getElementById('taxLotSortSelect')?.value || 'date';
    const btn = document.getElementById('btnTaxLotSortDir');
    if (btn) btn.textContent = metric === 'name'
        ? (taxLotSortDir === 'asc' ? '↑ A→Z' : '↓ Z→A')
        : (taxLotSortDir === 'desc' ? '↓ High→Low' : '↑ Low→High');
}

export function onTaxLotSortMetricChange() {
    const metric = document.getElementById('taxLotSortSelect')?.value || 'date';
    taxLotSortDir = metric === 'name' ? 'asc' : 'desc';
    syncTaxSortBtn();
    renderTaxLots();
}

export function toggleTaxLotSortDir() {
    taxLotSortDir = taxLotSortDir === 'desc' ? 'asc' : 'desc';
    syncTaxSortBtn();
    renderTaxLots();
}

export function setTaxLotsData(lots) {
    allLots = Array.isArray(lots) ? lots : [];
    expandedKeys.clear();
    renderTaxLots();
}

export function toggleAllTaxGroups() {
    const allOpen = lastFundGroupKeys.length > 0 && lastFundGroupKeys.every(k => expandedKeys.has(k));
    if (allOpen) expandedKeys.clear();
    else lastFundGroupKeys.forEach(k => expandedKeys.add(k));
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
    if (expandedKeys.has(key)) expandedKeys.delete(key);
    else expandedKeys.add(key);
    renderTaxLots();
}

function groupLotsByFund(lots) {
    const map = new Map();
    for (const l of lots) {
        const key = `${l.folio}|${l.isin}`;
        if (!map.has(key)) {
            map.set(key, {
                key, folio: l.folio, isin: l.isin, fund_name: l.fund_name,
                amc: detectFundHouse(l.fund_name), latestSale: l.sale_date,
                items: [], units: 0, cost: 0, proceeds: 0, gain: 0, stcg: 0, ltcg: 0,
            });
        }
        const g = map.get(key);
        g.items.push(l);
        if (l.sale_date > g.latestSale) g.latestSale = l.sale_date;
        g.units += l.units_sold;
        g.cost += l.cost_of_acquisition;
        g.proceeds += l.net_sale_consideration + (l.stt_paid || 0);
        g.gain += l.capital_gain;
        if ((l.gain_term || '').toUpperCase() === 'LTCG') g.ltcg += l.capital_gain;
        else g.stcg += l.capital_gain;
    }
    const metric = document.getElementById('taxLotSortSelect')?.value || 'date';
    const dir = taxLotSortDir === 'asc' ? 1 : -1;
    return Array.from(map.values()).sort((a, b) => {
        if (metric === 'name') return dir * a.fund_name.localeCompare(b.fund_name);
        if (metric === 'gain') return dir * (a.gain - b.gain);
        if (metric === 'proceeds') return dir * (a.proceeds - b.proceeds);
        if (metric === 'cost') return dir * (a.cost - b.cost);
        if (metric === 'days') return dir * ((a.items[0]?.holding_days || 0) - (b.items[0]?.holding_days || 0));
        return dir * a.latestSale.localeCompare(b.latestSale);
    });
}
function renderLotTable(items, showFundCol) {
    const metric = document.getElementById('taxLotSortSelect')?.value || 'date';
    const dir = taxLotSortDir === 'asc' ? 1 : -1;
    const grossOf = (x) => (x.net_sale_consideration || 0) + (x.stt_paid || 0);
    const sorted = items.slice().sort((a, b) => {
        if (metric === 'name') return dir * a.fund_name.localeCompare(b.fund_name);
        if (metric === 'gain') return dir * (a.capital_gain - b.capital_gain);
        if (metric === 'proceeds') return dir * (grossOf(a) - grossOf(b));
        if (metric === 'cost') return dir * (a.cost_of_acquisition - b.cost_of_acquisition);
        if (metric === 'days') return dir * (a.holding_days - b.holding_days);
        return dir * a.sale_date.localeCompare(b.sale_date);
    });
    return `<div data-pingpong="wiggle" onclick="event.stopPropagation()" class="w-full max-w-full overflow-x-auto no-scrollbar cursor-default">
        <table class="w-full text-left text-[11px] whitespace-nowrap">
            <thead class="text-slate-400 border-b border-border/60">
                <tr>${showFundCol ? '<th class="py-1 pr-2">Fund / Folio</th>' : ''}<th class="py-1 pr-2">Buy → Sell</th><th class="py-1 px-1.5">Term</th><th class="py-1 px-1.5">Units</th><th class="py-1 px-1.5 text-right">Total Cost</th><th class="py-1 px-1.5 text-right">Sale Value</th><th class="py-1 pl-1.5 text-right">Booked P&amp;L</th></tr>
            </thead>
            <tbody class="divide-y divide-border/40">${sorted.map(i => {
                const isLtcg = (i.gain_term || '').toUpperCase() === 'LTCG';
                const badge = isLtcg ? 'bg-emerald-500/15 text-emerald-400' : 'bg-amber-500/15 text-amber-300';
                const sttVal = i.stt_paid || 0;
                const saleSub = sttVal > 0
                    ? `<div class="text-[10px]"><span class="text-rose-400">STT: ₹${sttVal.toFixed(2)}</span> • <span class="text-slate-400">Net: ${fmtINR(i.net_sale_consideration)}</span></div>`
                    : '';
                return `<tr>
                    ${showFundCol ? `<td class="py-1.5 pr-2"><div class="font-semibold text-slate-100">${escHtml(i.fund_name)}</div><div class="text-[10px] text-slate-400">Folio ${escHtml(i.folio)}</div></td>` : ''}
                    <td class="py-1.5 pr-2 font-mono whitespace-nowrap">${escHtml(i.purchase_date)} → <b>${escHtml(i.sale_date)}</b> <span class="text-slate-400">(${i.holding_days}d)</span></td>
                    <td class="py-1.5 px-1.5"><span class="px-1.5 py-0.5 rounded text-[10px] font-bold ${badge}">${escHtml(i.gain_term)}</span></td>
                    <td class="py-1.5 px-1.5 whitespace-nowrap">${i.units_sold.toFixed(3)}</td>
                    <td class="py-1.5 px-1.5 text-right whitespace-nowrap">${fmtINR(i.cost_of_acquisition)}</td>
                    <td class="py-1.5 px-1.5 text-right whitespace-nowrap"><div>${fmtINR(grossOf(i))}</div>${saleSub}</td>
                    <td class="py-1.5 pl-1.5 text-right whitespace-nowrap font-semibold ${signClass(i.capital_gain)}">${fmtINR(i.capital_gain)}</td>
                </tr>`;
            }).join('')}</tbody>
        </table></div>`;
}

export function renderTaxLots() {
    syncTaxSortBtn();
    const listEl = document.getElementById('taxLotsList');
    const countEl = document.getElementById('taxLotsCount');
    if (!listEl) return;

    const byAmc = Boolean(document.getElementById('taxGroupByAmcToggle')?.checked);
    const byFund = Boolean(document.getElementById('taxGroupByFundToggle')?.checked);
    const expBtn = document.getElementById('btnTaxExpandAll');
    if (expBtn) expBtn.classList.toggle('hidden', !byFund);

    const q = (document.getElementById('taxLotSearch')?.value || '').trim().toLowerCase();
    const filtered = allLots.filter(l => {
        if (termFilter !== 'all' && (l.gain_term || '').toUpperCase() !== termFilter) return false;
        if (q && !`${l.fund_name} ${l.folio} ${l.isin} ${l.financial_year}`.toLowerCase().includes(q)) return false;
        return true;
    });

    const totSale = filtered.reduce((acc, x) => acc + (x.net_sale_consideration || 0) + (x.stt_paid || 0), 0);
    const totCost = filtered.reduce((acc, x) => acc + (x.cost_of_acquisition || 0), 0);
    window.__mfFilteredSale = { totSale, totCost, minSaleDate: filtered.reduce((m, x) => (!m || x.sale_date < m ? x.sale_date : m), '') };
    const saleEl = document.getElementById('cgSaleTotal');
    const costSubEl = document.getElementById('cgCostSub');
    if (saleEl) saleEl.textContent = fmtINR(totSale);
    if (costSubEl) costSubEl.textContent = `Cost: ${inrCompact.format(totCost)} • Reinv: ${inrCompact.format(window.__mfLastReinv || 0)}`;

    const fundGroups = groupLotsByFund(filtered);
    lastFundGroupKeys = byFund ? fundGroups.map(g => g.key) : [];
    const allOpen = lastFundGroupKeys.length > 0 && lastFundGroupKeys.every(k => expandedKeys.has(k));
    if (expBtn) expBtn.textContent = allOpen ? '▴ Collapse All' : '▾ Expand All';
    if (countEl) countEl.textContent = `Showing ${filtered.length} of ${allLots.length} sold tranches across ${fundGroups.length} fund${fundGroups.length === 1 ? '' : 's'}`;
    if (filtered.length === 0) {
        listEl.innerHTML = `<div class="bg-bg border border-border rounded-xl p-3.5 text-xs text-slate-400">No booked gains or losses for the selected filter.</div>`;
        return;
    }

    const renderFundCard = (g) => {
        const isOpen = expandedKeys.has(g.key);
        const totStt = g.items.reduce((acc, x) => acc + (x.stt_paid || 0), 0);
        return `<div onclick="toggleTaxLotGroup('${escHtml(g.key)}')" role="button" tabindex="0"
            class="bg-bg hover:bg-cardHover border ${isOpen ? 'border-blue-500/60' : 'border-border'} rounded-xl p-2.5 text-xs cursor-pointer transition space-y-1.5 min-w-0">
            <div class="flex items-start justify-between gap-2 min-w-0">
                <div class="min-w-0 flex-1">
                    <div class="font-semibold text-slate-100 truncate">${escHtml(g.fund_name)}</div>
                    <div class="text-[11px] text-slate-400 truncate">Folio ${escHtml(g.folio)} • <b>${g.items.length}</b> tranche${g.items.length > 1 ? 's' : ''} • Latest ${escHtml(g.latestSale)}</div>
                </div>
                <div class="flex items-center gap-1.5 shrink-0 text-[11px]">
                    <span class="text-slate-400">Net: <b class="${signClass(g.gain)}">${fmtINR(g.gain)}</b></span>
                    <span class="text-slate-400 text-[10px]">${isOpen ? '▲' : '▼'}</span>
                </div>
            </div>
            <div data-pingpong class="flex items-center gap-3 overflow-x-auto no-scrollbar whitespace-nowrap text-[11px] pt-1 border-t border-border/50">
                <span class="text-slate-400 shrink-0">Cost: <b class="text-slate-200">${fmtINR(g.cost)}</b></span>
                <span class="text-slate-400 shrink-0">Sale: <b class="text-blue-300">${fmtINR(g.proceeds)}</b>${totStt > 0 ? ` <span class="text-rose-400 text-[10px]">(STT ₹${totStt.toFixed(2)} • Net ${fmtINR(g.proceeds - totStt)})</span>` : ''}</span>
                ${g.stcg !== 0 ? `<span class="text-amber-300 shrink-0">STCG: <b>${fmtINR(g.stcg)}</b></span>` : ''}
                ${g.ltcg !== 0 ? `<span class="text-emerald-400 shrink-0">LTCG: <b>${fmtINR(g.ltcg)}</b></span>` : ''}
            </div>
            ${isOpen ? `<div class="pt-2 border-t border-border/70">${renderLotTable(g.items, false)}</div>` : ''}
        </div>`;
    };
    if (!byAmc && !byFund) {
        listEl.innerHTML = `<div class="bg-bg border border-border rounded-xl p-2.5">${renderLotTable(filtered, true)}</div>`;
        return;
    }
    if (!byAmc && byFund) {
        listEl.innerHTML = fundGroups.map(renderFundCard).join('');
        return;
    }

    const metric = document.getElementById('taxLotSortSelect')?.value || 'date';
    const dir = taxLotSortDir === 'asc' ? 1 : -1;
    const amcMap = new Map();
    for (const fg of fundGroups) {
        if (!amcMap.has(fg.amc)) amcMap.set(fg.amc, { amc: fg.amc, funds: [], gain: 0, cost: 0, proceeds: 0, stcg: 0, ltcg: 0, latestSale: fg.latestSale });
        const a = amcMap.get(fg.amc);
        a.funds.push(fg); a.gain += fg.gain; a.cost += fg.cost; a.proceeds += fg.proceeds; a.stcg += fg.stcg; a.ltcg += fg.ltcg;
        if (fg.latestSale > a.latestSale) a.latestSale = fg.latestSale;
    }
    listEl.innerHTML = Array.from(amcMap.values()).sort((a, b) => {
        if (metric === 'name') return dir * a.amc.localeCompare(b.amc);
        if (metric === 'proceeds') return dir * (a.proceeds - b.proceeds);
        if (metric === 'cost') return dir * (a.cost - b.cost);
        if (metric === 'date') return dir * a.latestSale.localeCompare(b.latestSale);
        return dir * (a.gain - b.gain);
    }).map(a => {
        const body = byFund ? a.funds.map(renderFundCard).join('') : `<div class="bg-bg border border-border rounded-xl p-2.5">${renderLotTable(a.funds.flatMap(f => f.items), true)}</div>`;
        return `<div class="bg-card/50 border border-border rounded-2xl p-2.5 sm:p-3 space-y-2 min-w-0">
            <div class="px-1 pb-1.5 border-b border-border/80 space-y-1 min-w-0">
                <div class="flex items-center justify-between gap-2">
                    <div class="flex items-center gap-2 min-w-0"><span class="text-sm font-bold text-blue-300 truncate">${escHtml(a.amc)}</span><span class="px-2 py-0.5 rounded-full bg-bg border border-border text-[10px] text-slate-300 shrink-0">${a.funds.length} fund${a.funds.length > 1 ? 's' : ''}</span></div>
                    <span class="text-[11px] shrink-0"><span class="text-slate-400">Net:</span> <b class="${signClass(a.gain)}">${fmtINR(a.gain)}</b></span>
                </div>
                <div data-pingpong class="flex items-center gap-3 overflow-x-auto no-scrollbar whitespace-nowrap text-[11px]">
                    <span class="shrink-0"><span class="text-slate-400">Cost:</span> <b class="text-slate-200">${fmtINR(a.cost)}</b></span>
                    <span class="shrink-0"><span class="text-slate-400">Sale:</span> <b class="text-blue-300">${fmtINR(a.proceeds)}</b></span>
                    ${a.stcg !== 0 ? `<span class="shrink-0"><span class="text-slate-400">STCG:</span> <b class="text-amber-300">${fmtINR(a.stcg)}</b></span>` : ''}
                    ${a.ltcg !== 0 ? `<span class="shrink-0"><span class="text-slate-400">LTCG:</span> <b class="text-emerald-400">${fmtINR(a.ltcg)}</b></span>` : ''}
                </div>
            </div>
            <div class="space-y-2 min-w-0">${body}</div>
        </div>`;
    }).join('');
}
