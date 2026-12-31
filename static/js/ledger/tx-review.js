import { apiFetch, fmtINR, escHtml, isReadOnlyView, showAppToast, state } from '../core/index.js';
import { loadDashboard } from '../overview/index.js';

let reviewQueue = [];
let isinLinkQueue = [];

export function updateHitlTreeBadges(totalCount) {
    const n = Math.max(0, Number(totalCount) || 0);
    document.querySelectorAll('[data-hitl-tree-badge]').forEach(el => {
        el.textContent = String(n);
        el.classList.toggle('hidden', n === 0);
    });
}

export async function switchTxPane(pane) {
    const isReview = pane === 'review';
    document.getElementById('txPane-ledger')?.classList.toggle('hidden', isReview);
    document.getElementById('txPane-review')?.classList.toggle('hidden', !isReview);
    const bLed = document.getElementById('btnTxPaneLedger');
    const bRev = document.getElementById('btnTxPaneReview');
    if (bLed) bLed.className = !isReview ? 'px-3 py-1.5 rounded-lg text-xs font-semibold bg-blue-600 text-white transition' : 'px-3 py-1.5 rounded-lg text-xs font-semibold text-slate-400 hover:text-white transition';
    if (bRev) bRev.className = isReview ? 'px-3 py-1.5 rounded-lg text-xs font-semibold bg-blue-600 text-white transition inline-flex items-center gap-1.5' : 'px-3 py-1.5 rounded-lg text-xs font-semibold text-slate-400 hover:text-white transition inline-flex items-center gap-1.5';
    if (isReview) await refreshHitlHub();
}

export async function refreshHitlHub() {
    if (isReadOnlyView()) {
        reviewQueue = [];
        isinLinkQueue = [];
        updateHitlTreeBadges(0);
        renderHitlHubSections();
        return [];
    }
    const reqs = [apiFetch('/api/portfolio/reviews/pending')];
    if (state.user?.role === 'admin') reqs.push(apiFetch('/api/admin/isin-links/pending'));
    const [txRes, isinRes] = await Promise.all(reqs);
    reviewQueue = txRes?.ok ? await txRes.json() : [];
    isinLinkQueue = isinRes?.ok ? await isinRes.json() : [];
    const activeCount = reviewQueue.filter(r => r.review_status === 'pending_review').length + isinLinkQueue.length;
    updateHitlTreeBadges(activeCount || reviewQueue.length);
    renderHitlHubSections();
    return reviewQueue;
}

export async function checkPendingTxReviews(promptIfAny = false) {
    const items = await refreshHitlHub();
    const pendingCnt = items.filter(r => r.review_status === 'pending_review').length + isinLinkQueue.length;
    if (promptIfAny && pendingCnt > 0) {
        showAppToast(`${pendingCnt} item(s) need review in Transactions → Action Needed.`, 'warn');
    }
    return items;
}

export async function openHitlReviewModal() {
    if (isReadOnlyView()) {
        showAppToast('Switch back to your own vault to review ambiguous items.', 'warn');
        return;
    }
    if (window.switchTab) await window.switchTab('transactions');
    await switchTxPane('review');
}

export function closeHitlReviewModal() { switchTxPane('ledger'); }

function renderHitlHubSections() {
    const txBox = document.getElementById('hitlTxReviewSection');
    const isinBox = document.getElementById('hitlIsinReviewSection');
    if (txBox) {
        txBox.innerHTML = reviewQueue.length === 0
            ? `<div class="rounded-xl bg-bg border border-border p-4 text-xs text-slate-400">No pending or held portfolio transactions.</div>`
            : reviewQueue.map(item => {
                const cands = item.candidates || [];
                const candHtml = cands.map(c => `<label class="flex items-start gap-2 p-2 rounded-xl bg-card border border-border hover:border-blue-500 cursor-pointer text-[11px]"><input type="radio" name="hitlCand_${item.id}" value="${escHtml(c.tx_fingerprint)}" ${c.tx_fingerprint === item.preselected_fingerprint ? 'checked' : ''} class="mt-0.5" /><div class="flex-1 min-w-0"><div class="flex justify-between gap-2"><span class="font-semibold text-slate-100">${escHtml(c.tx_date)} • ${escHtml(c.tx_type)}</span><b>${fmtINR(Math.abs(c.gross_amount))}</b></div><div class="text-slate-400">Units: ${c.units.toFixed(4)} @ ₹${c.nav.toFixed(2)}</div></div></label>`).join('');
                return `<div class="bg-bg border border-amber-500/40 rounded-xl p-3 space-y-2 text-xs">
                    <div class="flex flex-wrap items-center justify-between gap-2"><span class="font-bold text-slate-100">${escHtml(item.fund_name)}</span><span class="px-2 py-0.5 rounded bg-amber-500/15 text-amber-300 border border-amber-500/30 text-[10px] font-mono">${escHtml(item.review_reason || item.review_status)}</span></div>
                    <div class="text-[11px] text-slate-300">${escHtml(item.tx_date)} • <b>${escHtml(item.tx_type)}</b> • ${item.units.toFixed(4)}u @ ₹${item.nav.toFixed(2)} • <b>${fmtINR(Math.abs(item.gross_amount))}</b> • Folio ${escHtml(item.folio_no)}</div>
                    ${candHtml ? `<div class="space-y-1.5">${candHtml}</div>` : ''}
                    <div class="flex flex-wrap gap-1.5 pt-1">
                        ${cands.length ? `<button type="button" onclick="submitHitlResolution(${item.id}, 'confirm_reversal')" class="px-2.5 py-1 rounded-lg bg-emerald-600 hover:bg-emerald-500 font-semibold text-white">Confirm Reversal</button>` : ''}
                        <button type="button" onclick="submitHitlResolution(${item.id}, 'confirm_genuine')" class="px-2.5 py-1 rounded-lg bg-blue-600 hover:bg-blue-500 font-semibold text-white">Genuine Tx</button>
                        <button type="button" onclick="submitHitlResolution(${item.id}, 'missing_outside_cas')" class="px-2.5 py-1 rounded-lg bg-amber-600/20 border border-amber-500/40 text-amber-200">Missing CAS (Hold)</button>
                        <button type="button" onclick="submitHitlResolution(${item.id}, 'delete')" class="px-2.5 py-1 rounded-lg bg-red-600/20 border border-red-500/40 text-red-300">Delete</button>
                    </div></div>`;
            }).join('');
    }
    if (isinBox) {
        isinBox.classList.toggle('hidden', isinLinkQueue.length === 0);
        isinBox.innerHTML = isinLinkQueue.length === 0 ? '' : `<div class="text-xs font-bold text-indigo-300">Admin: Multi-Scheme ISIN Links (${isinLinkQueue.length})</div>` + isinLinkQueue.map(g => `
            <div class="bg-bg border border-indigo-500/40 rounded-xl p-3 space-y-2 text-xs">
                <div class="flex items-center justify-between gap-2"><span class="font-mono font-bold text-slate-100">ISIN: ${escHtml(g.isin)}</span><span class="px-2 py-0.5 rounded bg-indigo-500/15 text-indigo-300 text-[10px] font-mono">${escHtml(g.reason)}</span></div>
                <div class="space-y-1.5">${g.candidates.map((c, idx) => `<label class="flex items-start gap-2 p-2 rounded-xl bg-card border border-border text-[11px]"><input type="checkbox" name="isinCode_${escHtml(g.isin)}" value="${c.scheme_code}" ${idx === 0 ? 'checked' : ''} class="mt-0.5" /><div class="flex-1"><b>${c.scheme_code}</b> — ${escHtml(c.scheme_name)} <span class="text-slate-400">(${escHtml(c.scheme_status)} • ${escHtml(c.min_nav_date || '?')} → ${escHtml(c.max_nav_date || '?')} • NAV ₹${(c.latest_nav || 0).toFixed(2)})</span></div></label>`).join('')}</div>
                <div class="flex flex-wrap gap-1.5">
                    <button type="button" onclick="submitIsinLinkResolution('${escHtml(g.isin)}', 'single')" class="px-2.5 py-1 rounded-lg bg-blue-600 hover:bg-blue-500 font-semibold text-white">Use Top Selected Only</button>
                    <button type="button" onclick="submitIsinLinkResolution('${escHtml(g.isin)}', 'stitch')" class="px-2.5 py-1 rounded-lg bg-emerald-600 hover:bg-emerald-500 font-semibold text-white">Stitch Selected Order</button>
                </div></div>`).join('');
    }
}

export async function submitHitlResolution(txId, action) {
    const selected = document.querySelector(`input[name="hitlCand_${txId}"]:checked`)?.value || null;
    const res = await apiFetch(`/api/portfolio/reviews/${txId}/resolve`, {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ action, matched_tx_fingerprint: selected }),
    });
    if (!res.ok) { const d = await res.json().catch(() => ({})); showAppToast(d.error || 'Failed resolving review item', 'warn'); return; }
    await refreshHitlHub();
    await loadDashboard();
    await window.loadTransactionsExplorer?.();
}

export async function submitIsinLinkResolution(isin, mode) {
    const codes = Array.from(document.querySelectorAll(`input[name="isinCode_${isin}"]:checked`)).map(el => Number(el.value)).filter(Boolean);
    if (!codes.length) { showAppToast('Select at least one scheme code.', 'warn'); return; }
    const res = await apiFetch(`/api/admin/isin-links/${encodeURIComponent(isin)}/resolve`, {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ mode, ordered_scheme_codes: codes }),
    });
    if (!res.ok) { const d = await res.json().catch(() => ({})); showAppToast(d.error || 'Failed resolving ISIN link', 'warn'); return; }
    showAppToast(`Resolved ISIN ${isin} (${mode}).`, 'success');
    await refreshHitlHub();
    await loadDashboard();
}
