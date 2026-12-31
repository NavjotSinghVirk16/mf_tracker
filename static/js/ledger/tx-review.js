import { apiFetch, fmtINR, escHtml, isReadOnlyView, showAppToast } from '../core/index.js';
import { loadDashboard } from '../overview/index.js';

let reviewQueue = [];
let reviewIdx = 0;

export async function checkPendingTxReviews(promptIfAny = false) {
    if (isReadOnlyView()) return [];
    const res = await apiFetch('/api/portfolio/reviews/pending');
    if (!res.ok) return [];
    reviewQueue = await res.json();
    if (promptIfAny && reviewQueue.some(r => r.review_status === 'pending_review')) {
        reviewIdx = 0;
        renderHitlModal();
    }
    return reviewQueue;
}

export async function openHitlReviewModal() {
    if (isReadOnlyView()) {
        showAppToast('Switch back to your own vault to review ambiguous transactions.', 'warn');
        return;
    }
    await checkPendingTxReviews(false);
    if (!reviewQueue.length) {
        showAppToast('No pending or held transactions to review.', 'info');
        return;
    }
    reviewIdx = 0;
    renderHitlModal();
}

export function closeHitlReviewModal() {
    document.getElementById('hitlReviewModal')?.classList.add('hidden');
}

function ensureHitlModalDom() {
    let modal = document.getElementById('hitlReviewModal');
    if (modal) return modal;
    modal = document.createElement('div');
    modal.id = 'hitlReviewModal';
    modal.className = 'hidden fixed inset-0 z-50 bg-black/75 backdrop-blur-sm flex items-center justify-center p-3';
    modal.innerHTML = `<div class="bg-card border border-amber-500/50 rounded-2xl max-w-xl w-full max-h-[88dvh] flex flex-col shadow-2xl overflow-hidden">
        <div id="hitlPinnedHeader" class="p-4 border-b border-border bg-bg/95 space-y-2 shrink-0"></div>
        <div id="hitlCandidatesScroll" class="p-4 overflow-y-auto space-y-2 flex-1 text-xs"></div>
        <div id="hitlFooterActions" class="p-3.5 border-t border-border bg-bg/95 flex flex-wrap items-center justify-between gap-2 shrink-0 text-xs"></div>
    </div>`;
    document.body.appendChild(modal);
    return modal;
}

function renderHitlModal() {
    const item = reviewQueue[reviewIdx];
    if (!item) { closeHitlReviewModal(); return; }
    const modal = ensureHitlModalDom();
    document.getElementById('hitlPinnedHeader').innerHTML = `
        <div class="flex items-center justify-between gap-2">
            <span class="text-xs font-bold text-amber-300">⚠️ Transaction Review (${reviewIdx + 1} of ${reviewQueue.length})</span>
            <span class="px-2 py-0.5 rounded bg-amber-500/15 text-amber-300 border border-amber-500/30 text-[10px] font-mono">${escHtml(item.review_reason || item.review_status)} • ${escHtml(item.confidence_level || 'review')}</span>
        </div>
        <div class="text-sm font-bold text-slate-100 leading-snug">${escHtml(item.fund_name)}</div>
        <div class="grid grid-cols-2 sm:grid-cols-4 gap-2 text-[11px] bg-card border border-border rounded-xl p-2.5">
            <div><span class="text-slate-400 block">Date / Type</span><b>${escHtml(item.tx_date)}</b> • ${escHtml(item.tx_type)}</div>
            <div><span class="text-slate-400 block">Units @ NAV</span><b>${item.units.toFixed(4)}</b> @ ₹${item.nav.toFixed(2)}</div>
            <div><span class="text-slate-400 block">Gross / Net</span><b>${fmtINR(Math.abs(item.gross_amount))}</b> / ${fmtINR(Math.abs(item.net_amount))}</div>
            <div><span class="text-slate-400 block">Folio / ISIN</span>${escHtml(item.folio_no)} • ${escHtml(item.isin)}</div>
        </div>
        ${item.description ? `<div class="text-[11px] text-slate-400 truncate">Note: ${escHtml(item.description)}</div>` : ''}`;
    const cands = item.candidates || [];
    document.getElementById('hitlCandidatesScroll').innerHTML = cands.length === 0
        ? `<div class="rounded-xl bg-bg border border-border p-3 text-slate-400">No matching counterpart transactions found in this folio within the reversal window.</div>`
        : `<div class="text-[11px] text-slate-400 font-semibold">Select Matching Counterpart (same Folio &amp; ISIN):</div>` + cands.map(c => `
            <label class="flex items-start gap-2.5 p-2.5 rounded-xl bg-bg border border-border hover:border-blue-500 cursor-pointer">
                <input type="radio" name="hitlCandRadio" value="${escHtml(c.tx_fingerprint)}" ${c.tx_fingerprint === item.preselected_fingerprint ? 'checked' : ''} class="mt-0.5" />
                <div class="flex-1 min-w-0">
                    <div class="flex justify-between gap-2"><span class="font-semibold text-slate-100">${escHtml(c.tx_date)} • ${escHtml(c.tx_type)}</span><b>${fmtINR(Math.abs(c.gross_amount))}</b></div>
                    <div class="text-[11px] text-slate-400">Units: ${c.units.toFixed(4)} @ ₹${c.nav.toFixed(2)} ${c.description ? `• ${escHtml(c.description)}` : ''}</div>
                </div>
            </label>`).join('');
    document.getElementById('hitlFooterActions').innerHTML = `
        <div class="flex flex-wrap gap-1.5">
            ${cands.length ? `<button type="button" onclick="submitHitlResolution(${item.id}, 'confirm_reversal')" class="px-3 py-1.5 rounded-xl bg-emerald-600 hover:bg-emerald-500 font-semibold text-white">Confirm Reversal Match</button>` : ''}
            <button type="button" onclick="submitHitlResolution(${item.id}, 'confirm_genuine')" class="px-3 py-1.5 rounded-xl bg-blue-600 hover:bg-blue-500 font-semibold text-white">Genuine Separate Tx</button>
            <button type="button" onclick="submitHitlResolution(${item.id}, 'missing_outside_cas')" class="px-2.5 py-1.5 rounded-xl bg-amber-600/20 border border-amber-500/40 text-amber-200">Missing Prior/Post CAS (Hold)</button>
        </div>
        <div class="flex gap-1.5">
            <button type="button" onclick="submitHitlResolution(${item.id}, 'later')" class="px-2.5 py-1.5 rounded-xl bg-bg border border-border text-slate-300">I'll Do It Later</button>
            <button type="button" onclick="submitHitlResolution(${item.id}, 'delete')" class="px-2.5 py-1.5 rounded-xl bg-red-600/20 border border-red-500/40 text-red-300">Delete</button>
        </div>`;
    modal.classList.remove('hidden');
}

export async function submitHitlResolution(txId, action) {
    const selected = document.querySelector('input[name="hitlCandRadio"]:checked')?.value || null;
    const res = await apiFetch(`/api/portfolio/reviews/${txId}/resolve`, {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ action, matched_tx_fingerprint: selected }),
    });
    if (!res.ok) {
        const d = await res.json().catch(() => ({}));
        showAppToast(d.error || 'Failed resolving review item', 'warn');
        return;
    }
    reviewQueue.splice(reviewIdx, 1);
    if (reviewQueue.length > 0 && action !== 'later') {
        reviewIdx = Math.min(reviewIdx, reviewQueue.length - 1);
        renderHitlModal();
    } else {
        closeHitlReviewModal();
    }
    await loadDashboard();
    await window.loadTransactionsExplorer?.();
}
