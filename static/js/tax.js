import { apiFetch, fmtINR, signClass, escHtml } from './api.js';

export async function loadCapitalGains() {
    const fySelect = document.getElementById('taxFySelect');
    const limit = document.getElementById('taxLimitInput').value || 125000;
    const params = new URLSearchParams({ limit });
    if (fySelect.value) params.set('fy', fySelect.value);

    const res = await apiFetch(`/api/capital-gains?${params.toString()}`);
    if (!res.ok) return;
    const data = await res.json();

    if (fySelect.options.length === 0) {
        fySelect.innerHTML = `<option value="">All FYs</option>` +
            data.available_financial_years.map(fy => `<option value="${escHtml(fy)}">FY ${escHtml(fy)}</option>`).join('');
    }

    const th = data.tax_harvesting;
    document.getElementById('thEligible').textContent = fmtINR(th.total_eligible_unrealised_ltcg);
    document.getElementById('thHeadroom').textContent = fmtINR(th.remaining_exemption_headroom);
    document.getElementById('thRecommended').textContent = fmtINR(th.recommended_harvest_gain);
    document.getElementById('thRedeemVal').textContent = fmtINR(th.recommended_redemption_amount);

    const candEl = document.getElementById('harvestCandidates');
    if (th.candidates.length === 0) {
        candEl.innerHTML = `<div class="bg-bg border border-border rounded-xl p-4 text-xs text-slate-400">No FIFO-safe LTCG harvest candidates available right now.</div>`;
    } else {
        candEl.innerHTML = th.candidates.map(c => `
          <div class="bg-bg border border-border rounded-xl p-3.5 text-xs space-y-2">
            <div class="flex items-start justify-between gap-2">
              <div>
                <div class="font-semibold text-slate-100">${escHtml(c.fund_name)}</div>
                <div class="text-[11px] text-slate-400">Folio: ${escHtml(c.folio)} • Bought ${escHtml(c.purchase_date)} (${c.holding_days}d)</div>
              </div>
              <span class="px-2 py-0.5 rounded bg-emerald-500/15 text-emerald-400 font-semibold">+${fmtINR(c.estimated_ltcg_harvested)} LTCG</span>
            </div>
            <div class="grid grid-cols-3 gap-2 pt-2 border-t border-border/60">
              <div><span class="text-slate-400 block text-[10px]">Redeem Units</span><b>${c.suggested_redeem_units.toFixed(4)}</b> ${c.is_partial_lot ? '(Partial)' : ''}</div>
              <div><span class="text-slate-400 block text-[10px]">Redeem Value</span><b>${fmtINR(c.redemption_value_of_suggested)}</b></div>
              <div><span class="text-slate-400 block text-[10px]">Cost Basis</span><b>${fmtINR(c.cost_basis_of_suggested)}</b></div>
            </div>
          </div>
        `).join('');
    }

    const s = data.summary;
    document.getElementById('cgSummaryGrid').innerHTML = `
        <div class="bg-bg border border-border rounded-xl p-3"><span class="text-slate-400 block text-[10px]">Equity STCG</span><b class="${signClass(s.equity_stcg)}">${fmtINR(s.equity_stcg)}</b></div>
        <div class="bg-bg border border-border rounded-xl p-3"><span class="text-slate-400 block text-[10px]">Equity LTCG</span><b class="${signClass(s.equity_ltcg)}">${fmtINR(s.equity_ltcg)}</b></div>
        <div class="bg-bg border border-border rounded-xl p-3"><span class="text-slate-400 block text-[10px]">Debt STCG</span><b class="${signClass(s.debt_stcg)}">${fmtINR(s.debt_stcg)}</b></div>
        <div class="bg-bg border border-border rounded-xl p-3"><span class="text-slate-400 block text-[10px]">Debt LTCG</span><b class="${signClass(s.debt_ltcg)}">${fmtINR(s.debt_ltcg)}</b></div>
    `;
}

