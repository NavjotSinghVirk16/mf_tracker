import { apiFetch, fmtINR, inrCompact, signClass, escHtml, partialInfoBadge, ambiguousInfoBadge, state } from '../core/index.js';
import { setTaxLotsData } from './tax-lots.js';

export function switchTaxPane(pane) {
    const isHarvest = pane === 'harvest';
    document.getElementById('taxPane-harvest')?.classList.toggle('hidden', !isHarvest);
    document.getElementById('taxPane-realised')?.classList.toggle('hidden', isHarvest);
    document.getElementById('realisedToolbar')?.classList.toggle('hidden', isHarvest);

    document.getElementById('btnTaxPaneHarvest').className = isHarvest
        ? 'px-3 py-1.5 rounded-lg text-xs font-semibold bg-blue-600 text-white transition'
        : 'px-3 py-1.5 rounded-lg text-xs font-semibold text-slate-400 hover:text-white transition';
    document.getElementById('btnTaxPaneRealised').className = !isHarvest
        ? 'px-3 py-1.5 rounded-lg text-xs font-semibold bg-blue-600 text-white transition'
        : 'px-3 py-1.5 rounded-lg text-xs font-semibold text-slate-400 hover:text-white transition';
}

export async function loadCapitalGains() {
    const fySelect = document.getElementById('taxFySelect');
    const limitEl = document.getElementById('taxLimitInput');
    const params = new URLSearchParams();
    if (limitEl?.value) params.set('limit', limitEl.value);
    if (fySelect.value && fySelect.value !== 'ALL') params.set('fy', fySelect.value);

    const res = await apiFetch(`/api/capital-gains?${params.toString()}`);
    if (!res.ok) return;
    const data = await res.json();
    if (limitEl && !limitEl.value && data.tax_harvesting?.annual_ltcg_exemption_limit) {
        limitEl.value = data.tax_harvesting.annual_ltcg_exemption_limit;
    }

    if (fySelect.options.length === 0) {
        const curFy = data.tax_harvesting?.current_fy || '';
        fySelect.innerHTML = `<option value="ALL" class="bg-card text-slate-100">All FYs</option>` +
            data.available_financial_years.map(fy =>
                `<option value="${escHtml(fy)}" class="bg-card text-slate-100" ${fy === curFy ? 'selected' : ''}>FY ${escHtml(fy)}</option>`
            ).join('');
        if (curFy) return loadCapitalGains();
    }

    const th = data.tax_harvesting;
    const thBadge = th.has_partial_history ? ` ${partialInfoBadge(th.partial_history_note)}` : '';
    const aBadge = data.has_ambiguous_txs ? ` ${ambiguousInfoBadge()}` : '';
    document.getElementById('thEligible').innerHTML = `${fmtINR(th.total_eligible_unrealised_ltcg)}${thBadge}${aBadge}`;
    document.getElementById('thHeadroomSub').textContent = `Headroom: ${fmtINR(th.remaining_exemption_headroom)}`;
    document.getElementById('thRecommended').innerHTML = `${fmtINR(th.recommended_harvest_gain)}${thBadge}${aBadge}`;
    document.getElementById('thRedeemSub').textContent = `Redeem: ${fmtINR(th.recommended_redemption_amount)}`;
    document.getElementById('harvestCountBadge').textContent = `(${th.candidates.length})`;
    document.getElementById('realisedCountBadge').textContent = `(${(data.lots || []).length})`;
    const s = data.summary;
    const eqTot = (s.equity_stcg || 0) + (s.equity_ltcg || 0);
    const dbTot = (s.debt_stcg || 0) + (s.debt_ltcg || 0) + (s.other_stcg || 0) + (s.other_ltcg || 0);
    const eqEl = document.getElementById('cgEqTotal');
    eqEl.textContent = fmtINR(eqTot);
    eqEl.className = `text-base sm:text-lg font-bold mt-0.5 ${signClass(eqTot)}`;
    document.getElementById('cgEqSplit').textContent = `STCG ${inrCompact.format(s.equity_stcg)} • LTCG ${inrCompact.format(s.equity_ltcg)}`;

    const dbEl = document.getElementById('cgDebtTotal');
    dbEl.textContent = fmtINR(dbTot);
    dbEl.className = `text-base sm:text-lg font-bold mt-0.5 ${signClass(dbTot)}`;
    document.getElementById('cgDebtSplit').textContent = `STCG ${inrCompact.format(s.debt_stcg + s.other_stcg)} • LTCG ${inrCompact.format(s.debt_ltcg + s.other_ltcg)}`;

    const candEl = document.getElementById('harvestCandidates');
    candEl.innerHTML = th.candidates.length === 0
        ? `<div class="bg-bg border border-border rounded-xl p-3.5 text-xs text-slate-400">No FIFO-safe LTCG harvest candidates available right now.</div>`
        : th.candidates.map(c => `<div class="bg-bg border border-border rounded-xl p-2.5 text-xs space-y-1.5">
            <div class="flex items-start justify-between gap-2">
                <div class="min-w-0">
                    <div class="font-semibold text-slate-100 leading-snug truncate">${escHtml(c.fund_name)}</div>
                    <div class="text-[11px] text-slate-400">Folio: ${escHtml(c.folio)} • Bought ${escHtml(c.purchase_date)} (${c.holding_days}d)</div>
                </div>
                <span class="px-2 py-0.5 rounded bg-emerald-500/15 text-emerald-400 font-semibold shrink-0">+${fmtINR(c.estimated_ltcg_harvested)}</span>
            </div>
            <div class="flex items-center justify-between text-[11px] text-slate-300 pt-1.5 border-t border-border/60">
                <span>Redeem: <b>${c.suggested_redeem_units.toFixed(4)}</b>u${c.is_partial_lot ? ' (Partial)' : ''}</span>
                <span>Val: <b>${fmtINR(c.redemption_value_of_suggested)}</b> <span class="text-slate-400">(Cost ${inrCompact.format(c.cost_basis_of_suggested)})</span></span>
            </div>
        </div>`).join('');

    const notesEl = document.getElementById('harvestNotesList');
    if (notesEl) notesEl.innerHTML = (th.notes || []).map(n => `<li>${escHtml(n)}</li>`).join('');
    setTaxLotsData(data.lots);
    const swDays = data.reinvest_switch_days ?? state.uiConfig?.reinvest_switch_days ?? 0;
    const buyDays = data.reinvest_purchase_days ?? state.uiConfig?.reinvest_purchase_days ?? 0;
    updateTaxChargesCard(fySelect.value, s.total_stt_paid || 0, swDays, buyDays);
}

async function updateTaxChargesCard(selectedFy, lotsStt, switchWin, buyWin) {
    const totEl = document.getElementById('cgTaxesTotal');
    const splitEl = document.getElementById('cgTaxesSplit');
    if (!totEl || !splitEl) return;

    const txParams = new URLSearchParams({ days: '0' });
    if (selectedFy && selectedFy !== 'ALL') {
        const startYr = parseInt(selectedFy.split('-')[0], 10);
        if (!isNaN(startYr)) {
            txParams.set('from', `${startYr}-04-01`);
            txParams.set('to', `${startYr + 1}-03-31`);
        }
    }
    try {
        const res = await apiFetch(`/api/transactions?${txParams.toString()}`);
        if (!res.ok) return;
        const txs = await res.json();
        const stamp = txs.reduce((acc, t) => acc + (t.stamp_duty || 0), 0);
        const stt = txs.reduce((acc, t) => acc + (t.stt || 0), 0) || lotsStt;
        totEl.textContent = fmtINR(stamp + stt);
        splitEl.textContent = `Stamp ${fmtINR(stamp)} • STT ${fmtINR(stt)}`;

        const saleMeta = window.__mfFilteredSale || { totSale: 0, totCost: 0 };
        const sales = txs
            .filter(t => ['redemption', 'switch-out'].includes((t.tx_type || '').toLowerCase()))
            .map(t => ({ ms: Date.parse(t.tx_date), rem: Math.abs(t.net_amount || 0), isSwitch: (t.tx_type || '').toLowerCase() === 'switch-out' }))
            .sort((a, b) => a.ms - b.ms);
        const buys = txs
            .filter(t => ['switch-in', 'purchase'].includes((t.tx_type || '').toLowerCase()))
            .map(t => ({ ms: Date.parse(t.tx_date), amt: Math.abs(t.gross_amount || 0), isSwitch: (t.tx_type || '').toLowerCase() === 'switch-in' }))
            .sort((a, b) => a.ms - b.ms);

        let reinv = 0;
        for (const b of buys) {
            let need = b.amt;
            for (const s of sales) {
                const diffDays = (b.ms - s.ms) / 86400000;
                const maxWindow = b.isSwitch ? switchWin : buyWin;
                if (s.rem > 0 && diffDays >= 0 && diffDays <= maxWindow) {
                    const take = Math.min(s.rem, need);
                    s.rem -= take;
                    need -= take;
                    reinv += take;
                    if (need <= 0.01) break;
                }
            }
        }
        reinv = Math.min(saleMeta.totSale, reinv);
        window.__mfLastReinv = reinv;
        const costSubEl = document.getElementById('cgCostSub');
        if (costSubEl) costSubEl.textContent = `Cost: ${inrCompact.format(saleMeta.totCost)} • Reinv: ${inrCompact.format(reinv)}`;
    } catch {
        totEl.textContent = fmtINR(lotsStt);
        splitEl.textContent = `Stamp ₹0.00 • STT ${fmtINR(lotsStt)}`;
    }
}
