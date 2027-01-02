import { apiFetch, fmtINR, fmtINRWhole, inrCompact, signClass, escHtml, partialInfoBadge, ambiguousInfoBadge, formatIsoToDdMmmYyyy } from '../core/index.js';
import { SORT_METRICS, extractUniqueFundHouses, applySortAndFilter, groupHoldingsByAmc } from './holdings-filter.js';
import { clearFundDeltaCache, getFundDeltas, hydrateFundDeltas, startKpiDeltaRotator, cycleKpiDelta } from './fund-deltas.js';
import { isFundExpanded, toggleFundExpand, renderExpandedFundBody } from './fund-drawer.js';

let dashboardData = null;
let holdingsFilter = 'active';
let holdingSortDir = 'desc';
const ALPHA_METRICS = new Set(['name', 'amc', 'isin', 'folio']);

function updateSortDirButton() {
    const btn = document.getElementById('btnHoldingSortDir');
    const metric = document.getElementById('holdingSortSelect')?.value || 'xirr';
    if (!btn) return;
    if (ALPHA_METRICS.has(metric)) btn.textContent = holdingSortDir === 'asc' ? '↑ A→Z' : '↓ Z→A';
    else btn.textContent = holdingSortDir === 'desc' ? '↓ High→Low' : '↑ Low→High';
}

export function onHoldingSortMetricChange() {
    const metric = document.getElementById('holdingSortSelect')?.value || 'xirr';
    holdingSortDir = ALPHA_METRICS.has(metric) ? 'asc' : 'desc';
    updateSortDirButton();
    renderHoldings();
}

export function toggleHoldingSortDir() {
    holdingSortDir = holdingSortDir === 'desc' ? 'asc' : 'desc';
    updateSortDirButton();
    renderHoldings();
}

function initOverviewControls() {
    const sortEl = document.getElementById('holdingSortSelect');
    if (sortEl && sortEl.options.length === 0) {
        sortEl.innerHTML = SORT_METRICS.map(o => `<option value="${o.value}" class="bg-card text-slate-100">${escHtml(o.label)}</option>`).join('');
        updateSortDirButton();
    }
    const filterEl = document.getElementById('holdingFilterSelect');
    if (!filterEl || !dashboardData) return;
    const prevVal = filterEl.value || 'all';
    const allFunds = [...(dashboardData.funds || []), ...(dashboardData.exited_funds || [])];
    const amcs = extractUniqueFundHouses(allFunds);

    filterEl.innerHTML = `
        <option value="all" class="bg-card text-slate-100">Filter: All Funds</option>
        <optgroup label="Asset Category" class="bg-card text-slate-400">
            <option value="cat:Equity" class="bg-card text-slate-100">Equity</option>
            <option value="cat:Debt" class="bg-card text-slate-100">Debt</option>
            <option value="cat:Hybrid" class="bg-card text-slate-100">Hybrid</option>
            <option value="cat:Other" class="bg-card text-slate-100">Other</option>
        </optgroup>
        <optgroup label="Plan Type" class="bg-card text-slate-400">
            <option value="plan:Direct" class="bg-card text-slate-100">Direct Plan</option>
            <option value="plan:Regular" class="bg-card text-slate-100">Regular Plan</option>
        </optgroup>
        <optgroup label="Performance & XIRR" class="bg-card text-slate-400">
            <option value="perf:profit" class="bg-card text-slate-100">Profit Making (&gt; ₹0)</option>
            <option value="perf:loss" class="bg-card text-slate-100">Loss Making (&lt; ₹0)</option>
            <option value="perf:today_gain" class="bg-card text-slate-100">1D Gainers (&gt; ₹0)</option>
            <option value="perf:today_loss" class="bg-card text-slate-100">1D Losers (&lt; ₹0)</option>
            <option value="perf:custom_xirr" class="bg-card text-slate-100">Custom XIRR %...</option>
        </optgroup>
        <optgroup label="Top Rankings" class="bg-card text-slate-400">
            <option value="top:value:5" class="bg-card text-slate-100">Top 5 by Current Value</option>
            <option value="top:value:10" class="bg-card text-slate-100">Top 10 by Current Value</option>
            <option value="top:invested:5" class="bg-card text-slate-100">Top 5 by Net Invested</option>
            <option value="top:invested:10" class="bg-card text-slate-100">Top 10 by Net Invested</option>
            <option value="top:gain:5" class="bg-card text-slate-100">Top 5 by Gain ₹</option>
            <option value="top:gain:10" class="bg-card text-slate-100">Top 10 by Gain ₹</option>
        </optgroup>
        <optgroup label="Fund House (AMC)" class="bg-card text-slate-400">
            ${amcs.map(a => `<option value="amc:${escHtml(a)}" class="bg-card text-slate-100">${escHtml(a)}</option>`).join('')}
        </optgroup>
    `;
    filterEl.value = prevVal;
}

export function onHoldingFilterSelectChange() {
    const val = document.getElementById('holdingFilterSelect')?.value || 'all';
    document.getElementById('customXirrWrap')?.classList.toggle('hidden', val !== 'perf:custom_xirr');
    renderHoldings();
}

export async function loadDashboard() {
    clearFundDeltaCache();
    const res = await apiFetch('/api/dashboard');
    if (!res.ok) return;
    dashboardData = await res.json();

    const oopInv = dashboardData.overall_out_of_pocket_invested ?? dashboardData.overall_invested;
    document.getElementById('kpiCurrent').textContent = fmtINR(dashboardData.overall_current_value);
    document.getElementById('kpiInvested').textContent = fmtINR(oopInv);
    const taxBasisEl = document.getElementById('kpiTaxBasis');
    if (taxBasisEl) taxBasisEl.textContent = `Tax Cost Basis: ${fmtINR(dashboardData.overall_invested)}`;
    const allocTotEl = document.getElementById('allocTotalLabel');
    if (allocTotEl) allocTotEl.textContent = `${dashboardData.funds.length} Active Fund${dashboardData.funds.length === 1 ? '' : 's'}`;

    const hasAnyHoldings = (dashboardData.funds?.length || 0) + (dashboardData.exited_funds?.length || 0) > 0;
    const todayPct = dashboardData.overall_current_value > 0
        ? (dashboardData.overall_todays_gain / Math.max(dashboardData.overall_current_value - dashboardData.overall_todays_gain, 1)) * 100
        : 0;
    if (hasAnyHoldings) {
        startKpiDeltaRotator(dashboardData.overall_todays_gain, todayPct);
    } else {
        const kpiEl = document.getElementById('kpiToday');
        if (kpiEl) {
            kpiEl.className = 'text-xs mt-1 text-slate-400 flex items-center justify-between gap-1.5';
            kpiEl.textContent = '1D: ₹0 (0.00%)';
        }
    }

    const unEl = document.getElementById('kpiUnrealised');
    unEl.textContent = fmtINR(dashboardData.overall_unrealised_gain);
    unEl.className = `text-lg sm:text-xl font-bold mt-1 ${signClass(dashboardData.overall_unrealised_gain)}`;
    const unPct = dashboardData.overall_invested > 0
        ? (dashboardData.overall_unrealised_gain / dashboardData.overall_invested) * 100
        : 0;
    document.getElementById('kpiUnrealisedPct').textContent = `${unPct.toFixed(2)}%`;

    const totEl = document.getElementById('kpiTotalGain');
    totEl.textContent = fmtINR(dashboardData.overall_gain);
    totEl.className = `text-lg sm:text-xl font-bold mt-1 ${signClass(dashboardData.overall_gain)}`;
    document.getElementById('kpiRealised').textContent = `Realised: ${fmtINR(dashboardData.overall_realised_gain)}`;

    const xirrEl = document.getElementById('kpiXirr');
    const pMsg = 'Partial CAS history: Value & Cost are exact; XIRR & earlier gains need prior statements.';
    const pBadge = dashboardData.has_partial_history ? ` ${partialInfoBadge(pMsg)}` : '';
    const aBadge = dashboardData.has_ambiguous_txs ? ` ${ambiguousInfoBadge()}` : '';
    totEl.innerHTML = `${fmtINR(dashboardData.overall_gain)}${pBadge}${aBadge}`;
    xirrEl.innerHTML = `${dashboardData.overall_xirr.toFixed(2)}%${pBadge}${aBadge}`;
    xirrEl.className = `text-lg sm:text-xl font-bold mt-1 flex items-center gap-1.5 ${signClass(dashboardData.overall_xirr)}`;

    initOverviewControls();
    renderAllocation(dashboardData.funds, dashboardData.overall_current_value);
    renderHoldings();
    if (hasAnyHoldings) hydrateFundDeltas(dashboardData.funds, renderHoldings);
}

function renderAllocation(funds, totalVal) {
    const totals = {};
    funds.forEach(f => { totals[f.category] = (totals[f.category] || 0) + f.current_value; });
    const colors = { Equity: '#3b82f6', Debt: '#10b981', Hybrid: '#f59e0b', Other: '#8b5cf6' };
    const bar = document.getElementById('allocBar');
    const legend = document.getElementById('allocLegend');
    bar.innerHTML = '';
    legend.innerHTML = '';

    Object.entries(totals).sort((a, b) => b[1] - a[1]).forEach(([cat, val]) => {
        const pct = totalVal > 0 ? (val / totalVal) * 100 : 0;
        const col = colors[cat] || '#64748b';
        bar.innerHTML += `<div style="width:${pct}%;background:${col}" title="${escHtml(cat)}: ${pct.toFixed(1)}%"></div>`;
        legend.innerHTML += `<div class="flex items-center gap-1.5"><span class="w-2.5 h-2.5 rounded-full" style="background:${col}"></span><span>${escHtml(cat)}: <b>${pct.toFixed(1)}%</b> (${inrCompact.format(val)})</span></div>`;
    });
}

export function setHoldingsFilter(mode) {
    holdingsFilter = mode;
    document.getElementById('btnShowActive').className = mode === 'active'
        ? 'px-3 py-1.5 rounded-lg text-xs font-semibold bg-blue-600 text-white'
        : 'px-3 py-1.5 rounded-lg text-xs font-semibold text-slate-400';
    document.getElementById('btnShowExited').className = mode === 'exited'
        ? 'px-3 py-1.5 rounded-lg text-xs font-semibold bg-blue-600 text-white'
        : 'px-3 py-1.5 rounded-lg text-xs font-semibold text-slate-400';
    renderHoldings();
}

function fmtDeltaCell(d) {
    if (!d) return `<span class="text-slate-500 font-medium">--</span>`;
    return `<span class="font-medium ${signClass(d.gain)}">${fmtINRWhole(d.gain)} <span class="text-[10px]">(${d.pct.toFixed(1)}%)</span></span>`;
}

function renderFundCard(f, nested) {
    const { w1, m1 } = f.is_active ? getFundDeltas(f.isin) : { w1: null, m1: null };
    const d1Pct = f.is_active && f.current_value > 0
        ? (f.todays_gain / Math.max(f.current_value - f.todays_gain, 1)) * 100 : 0;
    const d1Cell = f.is_active
        ? `<span class="font-medium ${signClass(f.todays_gain)}">${fmtINRWhole(f.todays_gain)} <span class="text-[10px]">(${d1Pct.toFixed(1)}%)</span></span>`
        : `<span class="font-medium text-slate-400">₹0</span>`;

    const expanded = isFundExpanded(f.folio, f.isin);
    const minBtn = expanded
        ? `<button type="button" onclick="event.stopPropagation(); closeFundDrawer()" title="Minimize"
            class="px-2 py-0.5 rounded-md bg-blue-600/20 hover:bg-blue-600/30 border border-blue-500/40 text-blue-300 text-xs font-bold">▲ Minimize</button>`
        : '';

    return `<div onclick="openFundDrawerByKey('${escHtml(f.folio)}','${escHtml(f.isin)}')" role="button" tabindex="0"
      class="bg-card ${expanded ? 'border-blue-500/70 ring-1 ring-blue-500/20' : 'hover:bg-cardHover border-border hover:border-blue-500/50'} border rounded-xl ${nested ? 'p-3' : 'p-3.5'} transition cursor-pointer">
      <div class="flex items-start justify-between gap-2">
        <div>
          <div class="text-sm font-semibold leading-snug">${escHtml(f.fund_name)}</div>
          <div class="text-[11px] text-slate-400 mt-0.5">Folio: ${escHtml(f.folio)} • ${escHtml(f.category)} • ${escHtml(f.isin)} • Units: ${f.active_units.toFixed(3)}${f.latest_nav_date ? ` • NAV Date: ${escHtml(formatIsoToDdMmmYyyy(f.latest_nav_date))}` : ''}</div>
        </div>
        <div class="flex items-center gap-1.5 shrink-0">
          ${minBtn}
          ${f.has_partial_history ? partialInfoBadge(f.partial_history_note) : ''}
          <span class="px-2 py-0.5 rounded-md bg-bg border border-border text-xs font-bold ${signClass(f.xirr)}">${f.is_annualized === false ? 'Return' : 'XIRR'} ${f.xirr.toFixed(1)}%</span>
        </div>
      </div>
      <div class="grid grid-cols-3 sm:grid-cols-6 gap-2 mt-2.5 pt-2.5 border-t border-border/70 text-xs">
        <div><span class="text-[10px] text-slate-400 block">${f.is_active ? 'Current Value' : 'Realised Gain'}</span><span class="font-bold">${fmtINR(f.is_active ? f.current_value : f.realised_gain)}</span></div>
        <div><span class="text-[10px] text-slate-400 block">${f.is_active ? 'Invested' : 'Units'}</span><span class="font-medium">${f.is_active ? fmtINR(f.amount_invested) : '0.000'}</span></div>
        <div><span class="text-[10px] text-slate-400 block">Unrealised P&L</span><span class="font-bold ${signClass(f.unrealised_gain)}">${fmtINR(f.unrealised_gain)} (${f.unrealised_gain_pct.toFixed(1)}%)</span></div>
        <div><span class="text-[10px] text-slate-400 block">1D Change</span>${d1Cell}</div>
        <div><span class="text-[10px] text-slate-400 block">1W Change</span>${fmtDeltaCell(w1)}</div>
        <div><span class="text-[10px] text-slate-400 block">1M Change</span>${fmtDeltaCell(m1)}</div>
      </div>
      ${expanded ? renderExpandedFundBody(f) : ''}
    </div>`;
}

export function openFundDrawerByKey(folio, isin) {
    if (!dashboardData) return;
    const all = [...(dashboardData.funds || []), ...(dashboardData.exited_funds || [])];
    const found = all.find(f => f.folio === folio && f.isin === isin);
    if (found) toggleFundExpand(found);
}

export function renderHoldings() {
    if (!dashboardData) return;
    const sortMetric = document.getElementById('holdingSortSelect')?.value || 'xirr';
    const baseList = holdingsFilter === 'active' ? dashboardData.funds : dashboardData.exited_funds;
    const list = applySortAndFilter(baseList, {
        search: document.getElementById('holdingSearch')?.value, sortMetric, sortDir: holdingSortDir,
        filterBy: document.getElementById('holdingFilterSelect')?.value || 'all',
        xirrOp: document.getElementById('customXirrOp')?.value || 'gte',
        xirrVal: parseFloat(document.getElementById('customXirrVal')?.value),
    });
    const countEl = document.getElementById('holdingsShownCount');
    if (countEl) countEl.textContent = `Showing ${list.length} of ${baseList.length}`;
    const container = document.getElementById('holdingsContainer');
    if (list.length === 0) {
        container.innerHTML = `<div class="bg-card border border-border rounded-2xl p-6 text-center text-xs text-slate-400">No holdings matched your filter criteria.</div>`;
        return;
    }
    if (!document.getElementById('groupByAmcToggle')?.checked) {
        container.innerHTML = list.map(f => renderFundCard(f, false)).join('');
        return;
    }
    container.innerHTML = groupHoldingsByAmc(list, { sortMetric, sortDir: holdingSortDir }).map(g => {
        const gainPct = g.invested > 0 ? (g.gain / g.invested) * 100 : 0;
        return `<div class="bg-card/50 border border-border rounded-2xl p-2.5 sm:p-3 space-y-2">
          <div class="flex flex-wrap items-center justify-between gap-2 px-1 pb-1.5 border-b border-border/80">
            <div class="flex items-center gap-2"><span class="text-sm font-bold text-blue-300">${escHtml(g.amc)}</span><span class="px-2 py-0.5 rounded-full bg-bg border border-border text-[10px] text-slate-300">${g.funds.length} fund${g.funds.length > 1 ? 's' : ''}</span></div>
            <div class="flex flex-wrap items-center gap-3 text-[11px]">
              <span><span class="text-slate-400">Val:</span> <b class="text-slate-100">${fmtINR(g.value)}</b></span>
              <span><span class="text-slate-400">Inv:</span> <b class="text-slate-200">${fmtINR(g.invested)}</b></span>
              <span><span class="text-slate-400">Gain:</span> <b class="${signClass(g.gain)}">${fmtINR(g.gain)} (${gainPct.toFixed(1)}%)</b></span>
              <span class="hidden sm:inline"><span class="text-slate-400">1D:</span> <b class="${signClass(g.today)}">${fmtINR(g.today)}</b></span>
            </div>
          </div>
          <div class="space-y-2">${g.funds.map(f => renderFundCard(f, true)).join('')}</div>
        </div>`;
    }).join('');
}
