import { apiFetch, fmtINR, escHtml, isReadOnlyView, showAppToast, showBoxSpinner, state } from '../core/index.js';
import { loadDashboard } from '../overview/index.js';
import { buildUnifiedCasReviewCardHtml } from './cas-review.js';

let reviewQueue = [];
let isinLinkQueue = [];
let stagedCasQueue = [];
let hitlCategoryFilter = 'all';
let hitlConfidenceFilter = 'all';
let unsubscribedIsinDrawerOpen = false;
let isHitlLoading = false;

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

export function setHitlConfidenceFilter(conf) {
    hitlConfidenceFilter = conf || 'all';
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
        stagedCasQueue = [];
        updateHitlTreeBadges(0);
        renderHitlHubSections();
        return [];
    }
    isHitlLoading = true;
    const txBox = document.getElementById('hitlTxReviewSection');
    if (txBox && reviewQueue.length === 0 && isinLinkQueue.length === 0 && stagedCasQueue.length === 0) {
        showBoxSpinner(txBox, 'Loading pending reviews and staged CAS statements...');
    }
    try {
        const reqs = [apiFetch('/api/portfolio/reviews/pending'), apiFetch('/api/cas/staged')];
        if (state.user?.role === 'admin') reqs.push(apiFetch('/api/admin/isin-links/pending'));
        const [txRes, casRes, isinRes] = await Promise.all(reqs);
        reviewQueue = txRes?.ok ? await txRes.json() : [];
        stagedCasQueue = casRes?.ok ? await casRes.json() : [];
        isinLinkQueue = isinRes?.ok ? await isinRes.json() : [];
        const subIsinCount = isinLinkQueue.filter(g => (g.subscriber_count || 0) > 0).length;
        const activeCount = reviewQueue.filter(r => r.review_status === 'pending_review').length + stagedCasQueue.length + subIsinCount;
        updateHitlTreeBadges(activeCount || reviewQueue.length);
    } finally {
        isHitlLoading = false;
        renderHitlHubSections();
    }
    return reviewQueue;
}

export async function checkPendingTxReviews(promptIfAny = false) {
    const items = await refreshHitlHub();
    const subIsinCount = isinLinkQueue.filter(g => (g.subscriber_count || 0) > 0).length;
    const pendingCnt = items.filter(r => r.review_status === 'pending_review').length + stagedCasQueue.length + subIsinCount;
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

function casPrintedAmt(tx) {
    return (tx.units || 0) > 0 ? Math.abs(tx.net_amount ?? tx.gross_amount ?? 0) : Math.abs(tx.gross_amount ?? tx.net_amount ?? 0);
}

function buildTxReviewCardHtml(item, inModal = false) {
    const cands = item.candidates || [];
    const rName = inModal ? `hitlModalCand_${item.id}` : `hitlCand_${item.id}`;
    const candHtml = cands.map(c => `<label class="flex items-start gap-2 p-2 rounded-xl bg-card border border-border hover:border-blue-500 cursor-pointer text-[11px]"><input type="radio" name="${rName}" value="${escHtml(c.tx_fingerprint)}" ${c.tx_fingerprint === item.preselected_fingerprint ? 'checked' : ''} class="mt-0.5" /><div class="flex-1 min-w-0 space-y-0.5"><div class="flex justify-between gap-2"><span class="font-semibold text-slate-100">${escHtml(c.tx_date)} • ${escHtml(c.tx_type)}</span><b>${fmtINR(casPrintedAmt(c))}</b></div><div class="text-slate-400">Units: ${c.units.toFixed(4)} @ ₹${c.nav.toFixed(4)}</div>${c.description ? `<div class="text-[10px] text-slate-300 break-words leading-snug">${escHtml(c.description)}</div>` : ''}</div></label>`).join('');
    const snaps = item.snapshot_pages || [];
    const defaultSnap = snaps.find(s => (s.label || '').includes('Suspected')) || snaps[0];
    const snapCount = snaps.length;
    const snapBtn = (!inModal && defaultSnap) ? `<button type="button" onclick="viewTxReviewSnapshot(${defaultSnap.tx_id}, ${defaultSnap.page_no}, ${item.id})" title="View CAS PDF Page Snapshot(s)" class="px-2 py-0.5 rounded bg-sky-500/20 hover:bg-sky-500/30 text-sky-300 border border-sky-500/40 text-[10px] font-semibold">🖼️ ${snapCount > 1 ? `PDF (${snapCount} pgs)` : `PDF Pg ${defaultSnap.page_no}`}</button>` : '';
    return `<div class="bg-bg border border-amber-500/40 rounded-xl p-3 space-y-2 text-xs"><div class="flex flex-wrap items-center justify-between gap-2"><span class="font-bold text-slate-100">${escHtml(item.fund_name)}</span><div class="flex items-center gap-1.5">${snapBtn}<span class="px-2 py-0.5 rounded bg-amber-500/15 text-amber-300 border border-amber-500/30 text-[10px] font-mono">${escHtml(item.review_reason || item.review_status)}</span></div></div><div class="text-[11px] text-slate-300">${escHtml(item.tx_date)} • <b>${escHtml(item.tx_type)}</b> • ${item.units.toFixed(4)}u @ ₹${item.nav.toFixed(4)} • <b>${fmtINR(casPrintedAmt(item))}</b> • Folio ${escHtml(item.folio_no)}</div>${item.description ? `<div class="text-[11px] text-slate-300 bg-card/80 border border-border/70 rounded-lg px-2.5 py-1.5 break-words leading-snug">${escHtml(item.description)}</div>` : ''}${candHtml ? `<div class="space-y-1.5">${candHtml}</div>` : ''}<div class="flex flex-wrap gap-1.5 pt-1">${cands.length ? `<button type="button" onclick="submitHitlResolution(${item.id}, 'confirm_reversal', ${inModal})" class="px-2.5 py-1 rounded-lg bg-emerald-600 hover:bg-emerald-500 font-semibold text-white">Confirm Reversal</button>` : ''}<button type="button" onclick="submitHitlResolution(${item.id}, 'confirm_genuine', ${inModal})" class="px-2.5 py-1 rounded-lg bg-blue-600 hover:bg-blue-500 font-semibold text-white">Genuine Tx</button><button type="button" onclick="submitHitlResolution(${item.id}, 'missing_outside_cas', ${inModal})" class="px-2.5 py-1 rounded-lg bg-amber-600/20 border border-amber-500/40 text-amber-200">Missing CAS (Hold)</button><button type="button" onclick="submitHitlResolution(${item.id}, 'delete', ${inModal})" class="px-2.5 py-1 rounded-lg bg-red-600/20 border border-red-500/40 text-red-300">Delete</button></div></div>`;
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
        modal.className = 'hidden fixed inset-0 z-50 bg-black/85 backdrop-blur-sm flex items-center justify-center p-2 sm:p-4';
        modal.innerHTML = `<div class="bg-card border border-border rounded-2xl max-w-6xl w-full max-h-[94dvh] flex flex-col overflow-hidden shadow-2xl"><div class="px-3.5 py-2 border-b border-border flex flex-wrap items-center justify-between gap-2 text-xs shrink-0"><div id="pdfSnapshotTabs" class="flex flex-wrap items-center gap-1.5"></div><button type="button" onclick="closePdfSnapshotModal()" class="px-2.5 py-1 rounded-lg bg-bg border border-border text-slate-300 hover:text-white">✕ Close</button></div><div class="flex-1 min-h-0 flex flex-col lg:flex-row overflow-hidden"><div id="pdfSnapshotTxPane" class="p-3 border-b lg:border-b-0 lg:border-r border-border bg-card/95 lg:w-[25rem] shrink-0 max-h-[38dvh] lg:max-h-none overflow-y-auto"></div><div class="p-2 overflow-auto flex-1 bg-bg flex items-start justify-center"><img id="pdfSnapshotImg" alt="CAS PDF Page Snapshot" class="max-w-full h-auto rounded-lg border border-border" /></div></div></div>`;
        document.body.appendChild(modal);
    }
    const txPane = document.getElementById('pdfSnapshotTxPane');
    if (txPane) {
        txPane.classList.toggle('hidden', !item);
        txPane.innerHTML = item ? buildTxReviewCardHtml(item, true) : '';
    }
    const tabsEl = document.getElementById('pdfSnapshotTabs');
    if (tabsEl) tabsEl.innerHTML = tabs.map(t => `<button type="button" onclick="viewTxReviewSnapshot(${t.tx_id}, ${t.page_no}, ${itemId})" class="px-2.5 py-1 rounded-lg text-[11px] font-semibold ${t.page_no === pageNo ? 'bg-blue-600 text-white' : 'bg-bg text-slate-300 border border-border hover:text-white'}">${escHtml(t.label)}</button>`).join('');
    const iEl = document.getElementById('pdfSnapshotImg');
    if (iEl?.src?.startsWith('blob:')) URL.revokeObjectURL(iEl.src);
    if (iEl) { iEl.src = blobUrl; iEl.dataset.activePage = String(pageNo); }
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
    const totalAll = reviewQueue.length + stagedCasQueue.length + isinLinkQueue.length;
    if (bar) {
        const tabs = [{ id: 'all', label: 'All', cnt: totalAll }, { id: 'cas_staged', label: 'CAS Identity Mismatches', cnt: stagedCasQueue.length }, { id: 'tx_pending', label: 'Reversals & Twins', cnt: pendingTxs.length }, { id: 'tx_hold', label: 'Held / Missing CAS', cnt: heldTxs.length }, { id: 'isin', label: 'Multi-Scheme ISINs', cnt: isinLinkQueue.length }].filter(t => t.id === 'all' || t.cnt > 0);
        if (!tabs.some(t => t.id === hitlCategoryFilter)) hitlCategoryFilter = 'all';
        bar.innerHTML = tabs.map(t => `<button type="button" onclick="setHitlCategoryFilter('${t.id}')" class="px-2.5 py-1 rounded-lg border text-[11px] font-medium whitespace-nowrap transition ${hitlCategoryFilter === t.id ? 'bg-blue-600 text-white border-blue-500' : 'bg-bg text-slate-400 border-border hover:text-white'}">${t.label} <span class="opacity-75">(${t.cnt})</span></button>`).join('');
    }
    const matchTxConf = (r) => {
        if (hitlConfidenceFilter === 'all') return true;
        const c = (r.confidence_level || '').toLowerCase();
        if (hitlConfidenceFilter === 'low') return c === 'low' || c === 'no_clear_match';
        if (hitlConfidenceFilter === 'none') return !c;
        return c === hitlConfidenceFilter;
    };
    const matchIsinConf = (g) => {
        if (hitlConfidenceFilter === 'all') return true;
        const c = (g.ai_hint?.confidence || '').toLowerCase();
        if (hitlConfidenceFilter === 'none') return !c;
        return c === hitlConfidenceFilter;
    };
    if (bar) {
        const confTabs = [
            { id: 'all', label: 'Any Confidence' },
            { id: 'high', label: 'High' },
            { id: 'medium', label: 'Medium' },
            { id: 'low', label: 'Low / Unclear' },
            { id: 'none', label: 'No AI Hint' },
        ];
        const confRow = `<div class="w-full flex items-center gap-1.5 overflow-x-auto no-scrollbar pt-1.5 mt-1.5 border-t border-border/60"><span class="text-[10px] text-slate-400 uppercase font-semibold shrink-0">Confidence:</span>${confTabs.map(ct => `<button type="button" onclick="setHitlConfidenceFilter('${ct.id}')" class="px-2 py-0.5 rounded-lg border text-[10px] font-medium whitespace-nowrap transition ${hitlConfidenceFilter === ct.id ? 'bg-purple-600 text-white border-purple-500' : 'bg-bg text-slate-400 border-border hover:text-white'}">${ct.label}</button>`).join('')}</div>`;
        bar.className = 'flex flex-wrap items-center gap-1.5';
        bar.innerHTML += confRow;
    }
    const showCasStaged = stagedCasQueue.length > 0 && (hitlCategoryFilter === 'all' || hitlCategoryFilter === 'cas_staged');
    const casStagedHtml = showCasStaged ? `<div class="space-y-2"><div class="text-xs font-bold text-amber-300">Staged CAS Statements Awaiting Identity Confirmation (${stagedCasQueue.length})</div>${stagedCasQueue.map(g => buildUnifiedCasReviewCardHtml(g, { isModal: false })).join('')}</div>` : '';
    const rawVisTxs = (hitlCategoryFilter === 'isin' || hitlCategoryFilter === 'cas_staged') ? [] : (hitlCategoryFilter === 'tx_pending' ? pendingTxs : (hitlCategoryFilter === 'tx_hold' ? heldTxs : reviewQueue));
    const visTxs = rawVisTxs.filter(matchTxConf);
    if (txBox) {
        txBox.classList.toggle('hidden', hitlCategoryFilter === 'isin');
        const txCardsHtml = visTxs.map(item => buildTxReviewCardHtml(item, false)).join('');
        const emptyHtml = (!casStagedHtml && !txCardsHtml) ? `<div class="rounded-xl bg-bg border border-border p-4 text-xs text-slate-400">No pending items in this filter.</div>` : '';
        txBox.innerHTML = `${casStagedHtml}${txCardsHtml}${emptyHtml}`;
    }
    const filteredIsinQueue = isinLinkQueue.filter(matchIsinConf);
    const showIsin = isinLinkQueue.length > 0 && (hitlCategoryFilter === 'all' || hitlCategoryFilter === 'isin');
    if (isinBox) {
        isinBox.classList.toggle('hidden', !showIsin);
        const subGroups = filteredIsinQueue.filter(g => (g.subscriber_count || 0) > 0);
        const otherGroups = filteredIsinQueue.filter(g => !(g.subscriber_count > 0));
        const highConfCount = isinLinkQueue.filter(g => (g.ai_hint?.confidence || '').toLowerCase() === 'high' && (g.ai_hint?.recommended_codes || []).length > 0).length;
        const ordinalLabel = (idx) => idx === 0 ? '1st • Current / Primary' : (idx === 1 ? '2nd • Older Fallback' : (idx === 2 ? '3rd • Older Fallback' : `${idx + 1}th • Older Fallback`));
        const renderHintBox = (h) => {
            if (!h) return '';
            const cCls = h.confidence === 'high' ? 'bg-emerald-500/20 text-emerald-300 border-emerald-500/40' : (h.confidence === 'low' ? 'bg-rose-500/20 text-rose-300 border-rose-500/40' : 'bg-amber-500/20 text-amber-300 border-amber-500/40');
            const actTxt = h.recommended_mode === 'stitch' ? `Stitch (${(h.recommended_codes || []).join(' → ')})` : `Use 1 (${(h.recommended_codes || [])[0] || ''})`;
            return `<div class="rounded-xl bg-purple-950/35 border border-purple-500/40 p-2.5 text-[11px] space-y-1"><div class="flex flex-wrap items-center justify-between gap-1.5"><span class="font-bold text-purple-200">✨ Gemini Hint: ${escHtml(actTxt)}</span><span class="px-2 py-0.5 rounded-full border text-[10px] font-bold uppercase ${cCls}">${escHtml(h.confidence)} confidence</span></div><div class="text-slate-300">${escHtml(h.reason)}</div></div>`;
        };
        const renderIsinCard = (g) => {
            const recList = g.ai_hint?.recommended_codes || [];
            const recRank = new Map(recList.map((code, i) => [Number(code), i]));
            const orderedCands = [...g.candidates].sort((a, b) => (recRank.has(a.scheme_code) ? recRank.get(a.scheme_code) : 999) - (recRank.has(b.scheme_code) ? recRank.get(b.scheme_code) : 999));
            const recCodes = new Set(recList.map(Number));
            const isChecked = (c, idx) => recCodes.size > 0 ? recCodes.has(c.scheme_code) : idx === 0;
            return `<div class="bg-bg border ${g.subscriber_count > 0 ? 'border-emerald-500/50' : 'border-indigo-500/40'} rounded-xl p-3 space-y-2 text-xs"><div class="flex flex-wrap items-center justify-between gap-2"><div class="flex items-center gap-2"><span class="font-mono font-bold text-slate-100">ISIN: ${escHtml(g.isin)}</span>${g.subscriber_count > 0 ? `<span class="px-2 py-0.5 rounded-full bg-emerald-500/20 text-emerald-300 border border-emerald-500/40 text-[10px] font-bold">★ ${g.subscriber_count} Active Portfolio(s)</span>` : ''}</div><div class="flex items-center gap-1.5"><button type="button" onclick="generateGeminiIsinHints('${escHtml(g.isin)}')" class="px-2 py-0.5 rounded bg-purple-600/25 hover:bg-purple-600/40 text-purple-200 border border-purple-500/40 text-[10px] font-semibold">✨ Hint</button><span class="px-2 py-0.5 rounded bg-indigo-500/15 text-indigo-300 text-[10px] font-mono">${escHtml(g.reason)}</span></div></div>${renderHintBox(g.ai_hint)}<div id="isinCandidates_${escHtml(g.isin)}" class="space-y-1.5">${orderedCands.map((c, idx) => `<div data-isin-row="${escHtml(g.isin)}" class="flex items-start gap-2 p-2 rounded-xl bg-card border border-border text-[11px]"><input type="checkbox" name="isinCode_${escHtml(g.isin)}" value="${c.scheme_code}" ${isChecked(c, idx) ? 'checked' : ''} class="mt-0.5" /><div class="flex-1 min-w-0"><div class="flex flex-wrap items-center gap-1.5 mb-0.5"><span data-order-badge="1" class="px-1.5 py-0.5 rounded font-semibold text-[10px] ${idx === 0 ? 'bg-blue-500/20 text-blue-300 border border-blue-500/40' : 'bg-slate-800 text-slate-300 border border-slate-700'}">${ordinalLabel(idx)}</span><b>${c.scheme_code}</b> — ${escHtml(c.scheme_name)} <span class="text-slate-400">(${escHtml(c.scheme_status)} • ${escHtml(c.min_nav_date || '?')} → ${escHtml(c.max_nav_date || '?')} • NAV ₹${(c.latest_nav || 0).toFixed(2)})</span></div>${formatAmfiHintsHtml(c)}</div><div class="flex flex-col gap-0.5 shrink-0"><button type="button" title="Move higher in Lookup Order" onclick="moveIsinCandidateRow('${escHtml(g.isin)}', this, -1)" class="px-1.5 py-0.5 rounded bg-slate-800 hover:bg-slate-700 text-[10px] text-slate-300 leading-none">▲</button><button type="button" title="Move lower in Lookup Order" onclick="moveIsinCandidateRow('${escHtml(g.isin)}', this, 1)" class="px-1.5 py-0.5 rounded bg-slate-800 hover:bg-slate-700 text-[10px] text-slate-300 leading-none">▼</button></div></div>`).join('')}</div><div class="flex flex-wrap gap-1.5"><button type="button" onclick="toggleSelectAllIsinCodes('${escHtml(g.isin)}')" class="px-2.5 py-1 rounded-lg bg-slate-800 hover:bg-slate-700 border border-border text-slate-200 font-semibold">Select All / Both</button><button type="button" onclick="submitIsinLinkResolution('${escHtml(g.isin)}', 'single')" class="px-2.5 py-1 rounded-lg bg-blue-600 hover:bg-blue-500 font-semibold text-white">Use 1st Selected Only</button><button type="button" onclick="submitIsinLinkResolution('${escHtml(g.isin)}', 'stitch')" class="px-2.5 py-1 rounded-lg bg-emerald-600 hover:bg-emerald-500 font-semibold text-white">Stitch in Lookup Order</button></div></div>`;
        };
        const orderHelper = `<div class="rounded-xl bg-blue-950/25 border border-blue-500/25 px-3 py-2 text-[11px] text-slate-300"><b class="text-blue-300">How Lookup Order Works:</b> <span class="font-semibold text-slate-100">1st (Current / Primary)</span> is checked first for current and recent NAVs. <span class="font-semibold text-slate-100">2nd, 3rd, etc. (Older Fallback)</span> are predecessor codes stitched chronologically behind it for older history—use <b>▲ / ▼</b> to adjust the order.</div>`;
        const aiToolbar = `<div class="flex flex-wrap items-center justify-between gap-2 bg-bg/80 border border-purple-500/30 rounded-xl p-2.5 text-xs"><span class="text-slate-300">✨ Gemini AI Disambiguation (public AMFI metadata only)</span><div class="flex flex-wrap items-center gap-1.5"><button type="button" onclick="generateGeminiIsinHints('')" class="px-2.5 py-1 rounded-lg bg-purple-600 hover:bg-purple-500 font-semibold text-white">1-Click Fetch All Hints (${isinLinkQueue.length})</button>${highConfCount > 0 ? `<button type="button" onclick="approveAllHighConfidenceIsinHints()" class="px-2.5 py-1 rounded-lg bg-emerald-600 hover:bg-emerald-500 font-semibold text-white">✓ Approve High-Confidence (${highConfCount})</button>` : ''}<button type="button" onclick="copyGeminiPromptForIsins()" class="px-2.5 py-1 rounded-lg bg-card hover:bg-cardHover border border-border text-slate-200">Copy Prompt</button><button type="button" onclick="promptPasteGeminiHints()" class="px-2.5 py-1 rounded-lg bg-card hover:bg-cardHover border border-border text-slate-200">Paste JSON</button></div></div>`;
        const otherBody = unsubscribedIsinDrawerOpen ? otherGroups.map(renderIsinCard).join('') : '';
        const otherDrawer = otherGroups.length ? `<details ${unsubscribedIsinDrawerOpen ? 'open' : ''} ontoggle="setUnsubscribedIsinDrawerOpen(this.open)" class="pt-1"><summary class="cursor-pointer text-xs font-bold text-indigo-300 hover:text-indigo-200 select-none">Other Unsubscribed AMFI Multi-Scheme ISINs (${otherGroups.length}) — click to expand</summary><div id="unsubIsinDrawerBody" class="mt-2 space-y-2.5">${otherBody}</div></details>` : '';
        isinBox.innerHTML = !showIsin ? '' : `${aiToolbar}${orderHelper}${subGroups.length ? `<div class="text-xs font-bold text-emerald-300">Subscribed by Active Portfolios (${subGroups.length})</div>${subGroups.map(renderIsinCard).join('')}` : ''}${otherDrawer}`;
    }
}


export async function submitHitlResolution(txId, action, fromModal = false) {
    const radioName = fromModal ? `hitlModalCand_${txId}` : `hitlCand_${txId}`;
    const selected = document.querySelector(`input[name="${radioName}"]:checked`)?.value || null;
    const res = await apiFetch(`/api/portfolio/reviews/${txId}/resolve`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ action, matched_tx_fingerprint: selected }) });
    if (!res.ok) { const d = await res.json().catch(() => ({})); showAppToast(d.error || 'Failed resolving review item', 'warn'); return; }
    if (fromModal) closePdfSnapshotModal();
    await refreshHitlHub(); await loadDashboard(); await window.loadTransactionsExplorer?.();
}

export function setUnsubscribedIsinDrawerOpen(isOpen) {
    const next = Boolean(isOpen);
    if (unsubscribedIsinDrawerOpen === next) return;
    unsubscribedIsinDrawerOpen = next;
    renderHitlHubSections();
}

export function moveIsinCandidateRow(isin, btnEl, delta) {
    const container = document.getElementById(`isinCandidates_${isin}`);
    const row = btnEl?.closest?.(`[data-isin-row="${isin}"]`);
    if (!container || !row) return;
    const rows = Array.from(container.querySelectorAll(`[data-isin-row="${isin}"]`));
    const idx = rows.indexOf(row);
    const target = idx + delta;
    if (target < 0 || target >= rows.length) return;
    if (delta < 0) container.insertBefore(row, rows[target]);
    else container.insertBefore(rows[target], row);
    Array.from(container.querySelectorAll(`[data-isin-row="${isin}"]`)).forEach((el, i) => {
        const badge = el.querySelector('[data-order-badge="1"]');
        if (!badge) return;
        badge.textContent = i === 0 ? '1st • Current / Primary' : (i === 1 ? '2nd • Older Fallback' : (i === 2 ? '3rd • Older Fallback' : `${i + 1}th • Older Fallback`));
        badge.className = `px-1.5 py-0.5 rounded font-semibold text-[10px] ${i === 0 ? 'bg-blue-500/20 text-blue-300 border border-blue-500/40' : 'bg-slate-800 text-slate-300 border border-slate-700'}`;
    });
}

export async function approveAllHighConfidenceIsinHints() {
    const cnt = isinLinkQueue.filter(g => (g.ai_hint?.confidence || '').toLowerCase() === 'high' && (g.ai_hint?.recommended_codes || []).length > 0).length;
    if (!cnt) { showAppToast('No high-confidence Gemini hints ready to approve.', 'info'); return; }
    if (!confirm(`Approve and apply all ${cnt} high-confidence Gemini ISIN recommendation(s)?`)) return;
    const res = await apiFetch('/api/admin/isin-links/approve-high-confidence', { method: 'POST' });
    const d = await res.json().catch(() => ({}));
    if (!res.ok) { showAppToast(d.error || 'Failed approving high-confidence hints', 'warn'); return; }
    showAppToast(d.message || `Approved ${cnt} high-confidence ISIN(s).`, 'success');
    await refreshHitlHub();
    await loadDashboard();
}

export function toggleSelectAllIsinCodes(isin) {
    const boxes = Array.from(document.querySelectorAll(`input[name="isinCode_${isin}"]`));
    if (!boxes.length) return;
    const allChecked = boxes.every(b => b.checked);
    boxes.forEach(b => { b.checked = !allChecked; });
}

export async function generateGeminiIsinHints(isin = '') {
    showAppToast(isin ? `Requesting Gemini hint for ${isin}...` : 'Fetching Gemini hints for all pending ISINs...', 'info');
    const res = await apiFetch('/api/admin/isin-links/ai-hints', {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ isin: isin || null, force_refresh: Boolean(isin) }),
    });
    const d = await res.json().catch(() => ({}));
    if (!res.ok) {
        console.error('[GeminiHints]', d.error || res.statusText);
        showAppToast(d.error || 'Failed generating Gemini hints', 'warn');
        return;
    }
    showAppToast(d.message || 'Gemini hints updated.', 'success');
    await refreshHitlHub();
}

export async function copyGeminiPromptForIsins() {
    const targets = isinLinkQueue.filter(g => (g.subscriber_count || 0) > 0);
    const limit = Number(state.uiConfig?.copy_prompt_limit) || isinLinkQueue.length;
    const list = (targets.length ? targets : isinLinkQueue).slice(0, limit).map(g => ({
        isin: g.isin, reason: g.reason,
        candidates: g.candidates.map(c => ({ scheme_code: c.scheme_code, scheme_name: c.scheme_name, amc: c.amc_name, isin_growth: c.isin_growth, isin_reinv: c.isin_reinv, status: c.scheme_status, min_nav_date: c.min_nav_date, max_nav_date: c.max_nav_date, latest_nav: c.latest_nav })),
    }));
    const prompt = `Return ONLY a JSON array [{"isin":"...","recommended_mode":"single|stitch","recommended_codes":[12345],"confidence":"high|medium|low","reason":"1-sentence reason"}] for these Indian mutual fund AMFI schemes:\n\n${JSON.stringify(list)}`;
    await navigator.clipboard?.writeText(prompt);
    showAppToast(`Copied Gemini prompt for ${list.length} ISIN(s) to clipboard.`, 'success');
}

export async function promptPasteGeminiHints() {
    const raw_json = prompt('Paste the JSON array returned by Gemini:');
    if (!raw_json || !raw_json.trim()) return;
    const res = await apiFetch('/api/admin/isin-links/import-hints', {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ raw_json }),
    });
    const d = await res.json().catch(() => ({}));
    if (!res.ok) { showAppToast(d.error || 'Invalid Gemini JSON', 'warn'); return; }
    showAppToast(d.message || 'Imported Gemini hints.', 'success');
    await refreshHitlHub();
}

export async function submitIsinLinkResolution(isin, mode) {
    const codes = Array.from(document.querySelectorAll(`input[name="isinCode_${isin}"]:checked`)).map(el => Number(el.value)).filter(Boolean);
    if (!codes.length) { showAppToast('Select at least one scheme code.', 'warn'); return; }
    const res = await apiFetch(`/api/admin/isin-links/${encodeURIComponent(isin)}/resolve`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ mode, ordered_scheme_codes: codes }) });
    if (!res.ok) { const d = await res.json().catch(() => ({})); showAppToast(d.error || 'Failed resolving ISIN link', 'warn'); return; }
    showAppToast(`Resolved ISIN ${isin} (${mode}).`, 'success'); await refreshHitlHub(); await loadDashboard();
}
