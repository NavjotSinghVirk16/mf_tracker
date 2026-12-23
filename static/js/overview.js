import { apiFetch, fmtINR, inrCompact, signClass, escHtml } from './api.js';

let dashboardData = null;
let holdingsFilter = 'active';

export async function loadDashboard() {
    const res = await apiFetch('/api/dashboard');
    dashboardData = await res.json();

    document.getElementById('kpiCurrent').textContent = fmtINR(dashboardData.overall_current_value);
    document.getElementById('kpiInvested').textContent = fmtINR(dashboardData.overall_invested);
    document.getElementById('kpiActiveCount').textContent = `${dashboardData.funds.length} Active Funds`;

    const todayPct = dashboardData.overall_current_value > 0
        ? (dashboardData.overall_todays_gain / dashboardData.overall_current_value) * 100
        : 0;
    const todayEl = document.getElementById('kpiToday');
    todayEl.textContent = `1D: ${fmtINR(dashboardData.overall_todays_gain)} (${todayPct.toFixed(2)}%)`;
    todayEl.className = `text-xs mt-1 ${signClass(dashboardData.overall_todays_gain)}`;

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
    xirrEl.textContent = `${dashboardData.overall_xirr.toFixed(2)}%`;
    xirrEl.className = `text-lg sm:text-xl font-bold mt-1 ${signClass(dashboardData.overall_xirr)}`;

    renderAllocation(dashboardData.funds, dashboardData.overall_current_value);
    renderHoldings();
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

export function renderHoldings() {
    if (!dashboardData) return;
    const q = document.getElementById('holdingSearch').value.toLowerCase();
    const list = (holdingsFilter === 'active' ? dashboardData.funds : dashboardData.exited_funds)
        .filter(f => f.fund_name.toLowerCase().includes(q) || f.folio.toLowerCase().includes(q) || f.isin.toLowerCase().includes(q));

    const container = document.getElementById('holdingsContainer');
    if (list.length === 0) {
        container.innerHTML = `<div class="bg-card border border-border rounded-2xl p-6 text-center text-xs text-slate-400">No holdings found. Upload a CAMS/KFintech CAS PDF in the Import tab.</div>`;
        return;
    }

    container.innerHTML = list.map(f => `
        <div class="bg-card hover:bg-cardHover border border-border rounded-2xl p-4 transition">
          <div class="flex items-start justify-between gap-2">
            <div>
              <div class="text-sm font-semibold leading-snug">${escHtml(f.fund_name)}</div>
              <div class="text-[11px] text-slate-400 mt-0.5">Folio: ${escHtml(f.folio)} • ${escHtml(f.category)} • ${escHtml(f.isin)}</div>
            </div>
            <span class="px-2 py-0.5 rounded-md bg-bg border border-border text-xs font-bold ${signClass(f.xirr)}">XIRR ${f.xirr.toFixed(1)}%</span>
          </div>
          <div class="grid grid-cols-3 sm:grid-cols-5 gap-2 mt-3 pt-3 border-t border-border/70 text-xs">
            <div><span class="text-[10px] text-slate-400 block">${f.is_active ? 'Current Value' : 'Realised Gain'}</span><span class="font-bold">${fmtINR(f.is_active ? f.current_value : f.realised_gain)}</span></div>
            <div><span class="text-[10px] text-slate-400 block">${f.is_active ? 'Invested' : 'Units'}</span><span class="font-medium">${f.is_active ? fmtINR(f.amount_invested) : '0.000'}</span></div>
            <div><span class="text-[10px] text-slate-400 block">Unrealised P&L</span><span class="font-bold ${signClass(f.unrealised_gain)}">${fmtINR(f.unrealised_gain)} (${f.unrealised_gain_pct.toFixed(1)}%)</span></div>
            <div class="hidden sm:block"><span class="text-[10px] text-slate-400 block">1D Change</span><span class="font-medium ${signClass(f.todays_gain)}">${fmtINR(f.todays_gain)}</span></div>
            <div class="hidden sm:block"><span class="text-[10px] text-slate-400 block">Active Units</span><span class="font-medium">${f.active_units.toFixed(3)}</span></div>
          </div>
        </div>
    `).join('');
}
