import { apiFetch, fmtINR, inrCompact, signClass, escHtml, partialInfoBadge, ambiguousInfoBadge, state, isReadOnlyView } from '../core/index.js';
import { setTaxLotsData } from './tax-lots.js';

const includedLossFolios = new Set();

export function toggleIncludeLossFolio(pairKey) {
    const clean = String(pairKey || '').trim().toUpperCase();
    if (!clean) return;
    if (includedLossFolios.has(clean)) includedLossFolios.delete(clean);
    else includedLossFolios.add(clean);
    loadCapitalGains();
}

export async function onTaxBufferChange(val) {
    const num = Math.max(0, Number(val) || 0);
    if (!isReadOnlyView()) {
        await apiFetch('/api/auth/profile', {
            method: 'POST', headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ display_name: state.user?.display_name || '', email: state.user?.email || '', sec_112a_buffer: num }),
        }).catch(() => {});
    }
    await loadCapitalGains();
}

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
    const bufEl = document.getElementById('taxBufferInput');
    const params = new URLSearchParams();
    if (limitEl?.value) params.set('limit', limitEl.value);
    if (bufEl && bufEl.value !== '') params.set('buffer', bufEl.value);
    if (fySelect.value && fySelect.value !== 'ALL') params.set('fy', fySelect.value);
    if (includedLossFolios.size > 0) params.set('include_loss_folios', Array.from(includedLossFolios).join(','));

    const res = await apiFetch(`/api/capital-gains?${params.toString()}`);
    if (!res.ok) return;
    const data = await res.json();
    if (limitEl && !limitEl.value && data.tax_harvesting?.annual_ltcg_exemption_limit) {
        limitEl.value = data.tax_harvesting.annual_ltcg_exemption_limit;
    }
    if (bufEl && bufEl.value === '' && data.tax_harvesting?.safety_buffer != null) {
        bufEl.value = data.tax_harvesting.safety_buffer;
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
        : th.candidates.map(c => {
            const isLossLeg = c.estimated_ltcg_harvested < 0;
            const badgeCls = isLossLeg ? 'bg-rose-500/15 text-rose-300' : 'bg-emerald-500/15 text-emerald-400';
            const badgeTxt = isLossLeg ? `${fmtINR(c.estimated_ltcg_harvested)} (FIFO Clear)` : `+${fmtINR(c.estimated_ltcg_harvested)}`;
            return `<div class="bg-bg border ${isLossLeg ? 'border-rose-500/40' : 'border-border'} rounded-xl p-2.5 text-xs space-y-1.5">
            <div class="flex items-start justify-between gap-2">
                <div class="min-w-0">
                    <div class="font-semibold text-slate-100 leading-snug truncate">${escHtml(c.fund_name)}</div>
                    <div class="text-[11px] text-slate-400">Folio: ${escHtml(c.folio)} • Bought ${escHtml(c.purchase_date)} (${c.holding_days}d)</div>
                </div>
                <span class="px-2 py-0.5 rounded ${badgeCls} font-semibold shrink-0">${badgeTxt}</span>
            </div>
            <div class="flex items-center justify-between text-[11px] text-slate-300 pt-1.5 border-t border-border/60">
                <span>Redeem: <b>${c.suggested_redeem_units.toFixed(4)}</b>u${c.is_partial_lot ? ' (Partial)' : ''}</span>
                <span>Val: <b>${fmtINR(c.redemption_value_of_suggested)}</b> <span class="text-slate-400">(Cost ${inrCompact.format(c.cost_basis_of_suggested)})</span></span>
            </div>
        </div>`;
        }).join('');

    const blockedBox = document.getElementById('blockedLossTranchesBox');
    const blocked = th.blocked_loss_tranches || [];
    if (blockedBox) {
        blockedBox.classList.toggle('hidden', blocked.length === 0);
        const excessTaxable = Math.max(0, (th.already_realised_equity_ltcg_this_fy || 0) - (th.annual_ltcg_exemption_limit || 125000));
        blockedBox.innerHTML = blocked.length === 0 ? '' : `<div class="rounded-xl bg-amber-950/25 border border-amber-500/35 p-3 space-y-2 text-xs">
            <div class="flex flex-wrap items-center justify-between gap-1">
                <span class="font-bold text-amber-300">Underwater LTCG Tranches Blocking Profitable Lots (${blocked.length})</span>
                <span class="text-[11px] text-slate-400">Toggle a fund to include its loss tranche and unlock the LTCG lots behind it</span>
            </div>
            <div class="space-y-2">${blocked.map(b => {
                const pairKey = `${b.folio}|${b.isin}`.toUpperCase();
                const netPos = b.net_harvestable_gain > 1;
                const badge = netPos
                    ? `<span class="px-2 py-0.5 rounded bg-emerald-500/15 text-emerald-300 border border-emerald-500/35 text-[10px] font-bold">Net Benefit: +${fmtINR(b.net_harvestable_gain)} Tax-Free LTCG</span>`
                    : `<span class="px-2 py-0.5 rounded bg-slate-800 text-slate-300 border border-border text-[10px] font-semibold">No Net Gain (${fmtINR(b.net_harvestable_gain)})</span>`;
                const explain = netPos
                    ? `Booking <b>-${fmtINR(b.estimated_loss)}</b> loss first unlocks <b>+${fmtINR(b.unlocked_ltcg_gain)}</b> LTCG behind it → harvests <b>+${fmtINR(b.net_harvestable_gain)}</b> net tax-free LTCG.`
                    : `Front loss (<b>-${fmtINR(b.estimated_loss)}</b>) exceeds the <b>+${fmtINR(b.unlocked_ltcg_gain)}</b> LTCG behind it.${excessTaxable > 0 ? ` However, booking this loss can still offset your <b>${fmtINR(excessTaxable)}</b> excess taxable LTCG this FY.` : ''}`;
                return `<div class="bg-bg border border-border rounded-xl p-2.5 space-y-1.5">
                    <div class="flex flex-wrap items-center justify-between gap-2">
                        <div class="min-w-0"><span class="font-semibold text-slate-100">${escHtml(b.fund_name)}</span> <span class="text-[11px] text-slate-400">• Folio ${escHtml(b.folio)} • Bought ${escHtml(b.purchase_date)} (${b.holding_days}d)</span></div>
                        <div class="flex items-center gap-2 shrink-0">${badge}<label class="inline-flex items-center gap-1.5 cursor-pointer select-none"><input type="checkbox" ${b.is_opted_in ? 'checked' : ''} onchange="toggleIncludeLossFolio('${escHtml(pairKey)}')" class="rounded border-border bg-card text-blue-500" /><span class="text-[11px] font-semibold text-blue-300">Include</span></label></div>
                    </div>
                    <div class="text-[11px] text-slate-300 leading-snug">${explain}</div>
                </div>`;
            }).join('')}</div>
        </div>`;
    }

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
