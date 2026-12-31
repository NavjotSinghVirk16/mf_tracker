import { apiFetch, fmtINR, escHtml, isReadOnlyView, showAppToast, state } from '../core/index.js';
import { loadDashboard } from '../overview/index.js';

let reviewQueue = [];
let isinLinkQueue = [];
let hitlCategoryFilter = 'all';

export function updateHitlTreeBadges(totalCount) {
    const n = Math.max(0, Number(totalCount) || 0);
    document.querySelectorAll('[data-hitl-tree-badge]').forEach(el => {
        el.textContent = String(n);
        el.classList.toggle('hidden', n === 0);
    });
}

export function setHitlCategoryFilter(cat) {
    hitlCategoryFilter = cat || 'all';
    renderHitlHubSections();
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
    if (promptIfAny && pendingCnt > 0) showAppToast(`${pendingCnt} item(s) need review in Transactions → Action Needed.`, 'warn');
    return items;
}

export async function openHitlReviewModal() {
    if (isReadOnlyView()) { showAppToast('Switch back to your own vault to review ambiguous items.', 'warn'); return; }
    if (window.switchTab) await window.switchTab('transactions');
    await switchTxPane('review');
}

export function closeHitlReviewModal() { switchTxPane('ledger'); }

export function closePdfSnapshotModal() {
    const m = document.getElementById('pdfSnapshotModal');
    const img = document.getElementById('pdfSnapshotImg');
    if (img?.src?.startsWith('blob:')) URL.revokeObjectURL(img.src);
    if (img) img.src = '';
    m?.classList.add('hidden');
}

export async function viewTxReviewSnapshot(txId, pageNo = 1, itemId = txId) {
    const item = reviewQueue.find(r => r.id === itemId);
    const tabs = item?.snapshot_pages?.length ? item.snapshot_pages : [{ tx_id: txId, page_no: pageNo, label: `PDF Page ${pageNo}` }];
    const res = await apiFetch(`/api/portfolio/reviews/${txId}/snapshot?page=${pageNo}`);
    if (!res.ok) { showAppToast('PDF page snapshot unavailable for this transaction.', 'warn'); return; }
    const blobUrl = URL.createObjectURL(await res.blob());
    let modal = document.getElementById('pdfSnapshotModal');
    if (!modal) {
        modal = document.createElement('div');
        modal.id = 'pdfSnapshotModal';
        modal.className = 'hidden fixed inset-0 z-50 bg-black/80 backdrop-blur-sm flex items-center justify-center p-3';
        modal.innerHTML = `<div class="bg-card border border-border rounded-2xl max-w-3xl w-full max-h-[90dvh] flex flex-col overflow-hidden shadow-2xl"><div class="px-4 py-2.5 border-b border-border flex flex-wrap items-center justify-between gap-2 text-xs"><div id="pdfSnapshotTabs" class="flex flex-wrap items-center gap-1.5"></div><button type="button" onclick="closePdfSnapshotModal()" class="px-2 py-1 rounded bg-bg text-slate-300 hover:text-white">✕ Close</button></div><div class="p-2 overflow-auto flex-1 bg-bg flex items-start justify-center"><img id="pdfSnapshotImg" alt="CAS PDF Page Snapshot" class="max-w-full h-auto rounded-lg border border-border" /></div></div>`;
        document.body.appendChild(modal);
    }
    const tabsEl = document.getElementById('pdfSnapshotTabs');
    if (tabsEl) tabsEl.innerHTML = tabs.map(t => `<button type="button" onclick="viewTxReviewSnapshot(${t.tx_id}, ${t.page_no}, ${itemId})" class="px-2.5 py-1 rounded-lg text-[11px] font-semibold ${t.tx_id === txId && t.page_no === pageNo ? 'bg-blue-600 text-white' : 'bg-bg text-slate-300 border border-border hover:text-white'}">${escHtml(t.label)}</button>`).join('');
    const iEl = document.getElementById('pdfSnapshotImg');
    if (iEl?.src?.startsWith('blob:')) URL.revokeObjectURL(iEl.src);
    if (iEl) iEl.src = blobUrl;
    modal.classList.remove('hidden');
}

function formatAmfiHintsHtml(c) {
    let rawPairs = '';
    try {
        const obj = JSON.parse(c.raw_json || '{}');
        rawPairs = Object.entries(obj).filter(([, v]) => String(v || '').trim() !== '' && String(v) !== '-').map(([k, v]) => `<span class="px-1.5 py-0.5 rounded bg-bg border border-border/80 text-[10px] text-slate-300"><b class="text-slate-400">${escHtml(k)}:</b> ${escHtml(String(v))}</span>`).join(' ');
    } catch { }
    const pills = [c.plan && `Plan: ${c.plan}`, c.option && `Option: ${c.option}`, c.raw_category || c.category, c.isin_growth && `Growth ISIN: ${c.isin_growth}`, c.isin_reinv && `Reinv ISIN: ${c.isin_reinv}`, `${c.nav_rows || 0} NAV rows`].filter(Boolean).map(t => `<span class="px-1.5 py-0.5 rounded bg-indigo-950/50 border border-indigo-500/30 text-[10px] text-indigo-200">${escHtml(t)}</span>`).join(' ');
    return `<div class="mt-1.5 space-y-1"><div class="flex flex-wrap gap-1">${pills}</div>${rawPairs ? `<details class="text-[10px] text-slate-400"><summary class="cursor-pointer hover:text-slate-200 select-none">AMFI Raw Metadata</summary><div class="mt-1 flex flex-wrap gap-1">${rawPairs}</div></details>` : ''}</div>`;
}

function renderHitlHubSections() {
    const bar = document.getElementById('hitlFilterBar');
    const txBox = document.getElementById('hitlTxReviewSection');
    const isinBox = document.getElementById('hitlIsinReviewSection');
    const pendingTxs = reviewQueue.filter(r => r.review_status === 'pending_review');
    const heldTxs = reviewQueue.filter(r => r.review_status === 'hold');
    const totalAll = reviewQueue.length + isinLinkQueue.length;
    if (bar) {
        const tabs = [{ id: 'all', label: 'All', cnt: totalAll }, { id: 'tx_pending', label: 'Reversals & Twins', cnt: pendingTxs.length }, { id: 'tx_hold', label: 'Held / Missing CAS', cnt: heldTxs.length }, { id: 'isin', label: 'Multi-Scheme ISINs', cnt: isinLinkQueue.length }].filter(t => t.id === 'all' || t.cnt > 0);
        if (!tabs.some(t => t.id === hitlCategoryFilter)) hitlCategoryFilter = 'all';
        bar.innerHTML = tabs.map(t => `<button type="button" onclick="setHitlCategoryFilter('${t.id}')" class="px-2.5 py-1 rounded-lg border text-[11px] font-medium whitespace-nowrap transition ${hitlCategoryFilter === t.id ? 'bg-blue-600 text-white border-blue-500' : 'bg-bg text-slate-400 border-border hover:text-white'}">${t.label} <span class="opacity-75">(${t.cnt})</span></button>`).join('');
    }
    const visTxs = hitlCategoryFilter === 'isin' ? [] : (hitlCategoryFilter === 'tx_pending' ? pendingTxs : (hitlCategoryFilter === 'tx_hold' ? heldTxs : reviewQueue));
    if (txBox) {
        txBox.classList.toggle('hidden', hitlCategoryFilter === 'isin');
        txBox.innerHTML = visTxs.length === 0 ? `<div class="rounded-xl bg-bg border border-border p-4 text-xs text-slate-400">No portfolio transactions in this filter.</div>` : visTxs.map(item => {
            const cands = item.candidates || [];
            const candHtml = cands.map(c => `<label class="flex items-start gap-2 p-2 rounded-xl bg-card border border-border hover:border-blue-500 cursor-pointer text-[11px]"><input type="radio" name="hitlCand_${item.id}" value="${escHtml(c.tx_fingerprint)}" ${c.tx_fingerprint === item.preselected_fingerprint ? 'checked' : ''} class="mt-0.5" /><div class="flex-1 min-w-0"><div class="flex justify-between gap-2"><span class="font-semibold text-slate-100">${escHtml(c.tx_date)} • ${escHtml(c.tx_type)}</span><b>${fmtINR(Math.abs(c.gross_amount))}</b></div><div class="text-slate-400">Units: ${c.units.toFixed(4)} @ ₹${c.nav.toFixed(2)}</div></div></label>`).join('');
            const firstSnap = (item.snapshot_pages || [])[0];
            const snapCount = (item.snapshot_pages || []).length;
            const snapBtn = firstSnap ? `<button type="button" onclick="viewTxReviewSnapshot(${firstSnap.tx_id}, ${firstSnap.page_no}, ${item.id})" title="View CAS PDF Page Snapshot(s)" class="px-2 py-0.5 rounded bg-sky-500/20 hover:bg-sky-500/30 text-sky-300 border border-sky-500/40 text-[10px] font-semibold">🖼️ ${snapCount > 1 ? `PDF (${snapCount} pgs)` : `PDF Pg ${firstSnap.page_no}`}</button>` : '';
            return `<div class="bg-bg border border-amber-500/40 rounded-xl p-3 space-y-2 text-xs"><div class="flex flex-wrap items-center justify-between gap-2"><span class="font-bold text-slate-100">${escHtml(item.fund_name)}</span><div class="flex items-center gap-1.5">${snapBtn}<span class="px-2 py-0.5 rounded bg-amber-500/15 text-amber-300 border border-amber-500/30 text-[10px] font-mono">${escHtml(item.review_reason || item.review_status)}</span></div></div><div class="text-[11px] text-slate-300">${escHtml(item.tx_date)} • <b>${escHtml(item.tx_type)}</b> • ${item.units.toFixed(4)}u @ ₹${item.nav.toFixed(2)} • <b>${fmtINR(Math.abs(item.gross_amount))}</b> • Folio ${escHtml(item.folio_no)}</div>${candHtml ? `<div class="space-y-1.5">${candHtml}</div>` : ''}<div class="flex flex-wrap gap-1.5 pt-1">${cands.length ? `<button type="button" onclick="submitHitlResolution(${item.id}, 'confirm_reversal')" class="px-2.5 py-1 rounded-lg bg-emerald-600 hover:bg-emerald-500 font-semibold text-white">Confirm Reversal</button>` : ''}<button type="button" onclick="submitHitlResolution(${item.id}, 'confirm_genuine')" class="px-2.5 py-1 rounded-lg bg-blue-600 hover:bg-blue-500 font-semibold text-white">Genuine Tx</button><button type="button" onclick="submitHitlResolution(${item.id}, 'missing_outside_cas')" class="px-2.5 py-1 rounded-lg bg-amber-600/20 border border-amber-500/40 text-amber-200">Missing CAS (Hold)</button><button type="button" onclick="submitHitlResolution(${item.id}, 'delete')" class="px-2.5 py-1 rounded-lg bg-red-600/20 border border-red-500/40 text-red-300">Delete</button></div></div>`;
        }).join('');
    }
    const showIsin = isinLinkQueue.length > 0 && (hitlCategoryFilter === 'all' || hitlCategoryFilter === 'isin');
    if (isinBox) {
        isinBox.classList.toggle('hidden', !showIsin);
        const subGroups = isinLinkQueue.filter(g => (g.subscriber_count || 0) > 0);
        const otherGroups = isinLinkQueue.filter(g => !(g.subscriber_count > 0));
        const renderIsinCard = (g) => `<div class="bg-bg border ${g.subscriber_count > 0 ? 'border-emerald-500/50' : 'border-indigo-500/40'} rounded-xl p-3 space-y-2 text-xs"><div class="flex flex-wrap items-center justify-between gap-2"><div class="flex items-center gap-2"><span class="font-mono font-bold text-slate-100">ISIN: ${escHtml(g.isin)}</span>${g.subscriber_count > 0 ? `<span class="px-2 py-0.5 rounded-full bg-emerald-500/20 text-emerald-300 border border-emerald-500/40 text-[10px] font-bold">★ ${g.subscriber_count} Active Portfolio(s)</span>` : ''}</div><span class="px-2 py-0.5 rounded bg-indigo-500/15 text-indigo-300 text-[10px] font-mono">${escHtml(g.reason)}</span></div><div class="space-y-1.5">${g.candidates.map((c, idx) => `<label class="flex items-start gap-2 p-2 rounded-xl bg-card border border-border text-[11px]"><input type="checkbox" name="isinCode_${escHtml(g.isin)}" value="${c.scheme_code}" ${idx === 0 ? 'checked' : ''} class="mt-0.5" /><div class="flex-1 min-w-0"><div><b>${c.scheme_code}</b> — ${escHtml(c.scheme_name)} <span class="text-slate-400">(${escHtml(c.scheme_status)} • ${escHtml(c.min_nav_date || '?')} → ${escHtml(c.max_nav_date || '?')} • NAV ₹${(c.latest_nav || 0).toFixed(2)})</span></div>${formatAmfiHintsHtml(c)}</div></label>`).join('')}</div><div class="flex flex-wrap gap-1.5"><button type="button" onclick="submitIsinLinkResolution('${escHtml(g.isin)}', 'single')" class="px-2.5 py-1 rounded-lg bg-blue-600 hover:bg-blue-500 font-semibold text-white">Use Top Selected Only</button><button type="button" onclick="submitIsinLinkResolution('${escHtml(g.isin)}', 'stitch')" class="px-2.5 py-1 rounded-lg bg-emerald-600 hover:bg-emerald-500 font-semibold text-white">Stitch Selected Order</button></div></div>`;
        isinBox.innerHTML = !showIsin ? '' : `${subGroups.length ? `<div class="text-xs font-bold text-emerald-300">Subscribed by Active Portfolios (${subGroups.length})</div>${subGroups.map(renderIsinCard).join('')}` : ''}${otherGroups.length ? `<div class="text-xs font-bold text-indigo-300 pt-1">Other AMFI Multi-Scheme ISINs (${otherGroups.length})</div>${otherGroups.map(renderIsinCard).join('')}` : ''}`;
    }
}

export async function submitHitlResolution(txId, action) {
    const selected = document.querySelector(`input[name="hitlCand_${txId}"]:checked`)?.value || null;
    const res = await apiFetch(`/api/portfolio/reviews/${txId}/resolve`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ action, matched_tx_fingerprint: selected }) });
    if (!res.ok) { const d = await res.json().catch(() => ({})); showAppToast(d.error || 'Failed resolving review item', 'warn'); return; }
    await refreshHitlHub(); await loadDashboard(); await window.loadTransactionsExplorer?.();
}

export async function submitIsinLinkResolution(isin, mode) {
    const codes = Array.from(document.querySelectorAll(`input[name="isinCode_${isin}"]:checked`)).map(el => Number(el.value)).filter(Boolean);
    if (!codes.length) { showAppToast('Select at least one scheme code.', 'warn'); return; }
    const res = await apiFetch(`/api/admin/isin-links/${encodeURIComponent(isin)}/resolve`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ mode, ordered_scheme_codes: codes }) });
    if (!res.ok) { const d = await res.json().catch(() => ({})); showAppToast(d.error || 'Failed resolving ISIN link', 'warn'); return; }
    showAppToast(`Resolved ISIN ${isin} (${mode}).`, 'success'); await refreshHitlHub(); await loadDashboard();
}
