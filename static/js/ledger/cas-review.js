import { apiFetch, escHtml, showAppToast, state } from '../core/index.js';
import { loadDashboard } from '../overview/index.js';

export function buildUnifiedCasReviewCardHtml(grp, opts = {}) {
    const isModal = Boolean(opts.isModal);
    const uid = escHtml(grp.rule_key);
    const domKey = grp.rule_key.replace(/[^a-zA-Z0-9_-]/g, '_');
    const nameMis = (grp.mismatches || []).find(m => m.field_key === 'name');
    const emailMis = (grp.mismatches || []).find(m => m.field_key === 'email');
    const panMis = (grp.mismatches || []).find(m => m.field_key === 'pan');
    const priorBadge = nameMis?.matches_prior_cas
        ? `<span class="px-2 py-0.5 rounded-full bg-emerald-500/15 text-emerald-300 border border-emerald-500/35 text-[10px] font-semibold">✓ Matches Prior CAS History</span>`
        : (nameMis ? `<span class="px-2 py-0.5 rounded-full bg-amber-500/15 text-amber-300 border border-amber-500/35 text-[10px] font-semibold">New Name vs. Profile &amp; History</span>` : '');
    const srcBadge = grp.source === 'imap'
        ? `<span class="px-2 py-0.5 rounded-full bg-indigo-500/15 text-indigo-300 border border-indigo-500/35 text-[10px] font-semibold">IMAP Auto-Fetch</span>`
        : `<span class="px-2 py-0.5 rounded-full bg-blue-500/15 text-blue-300 border border-blue-500/35 text-[10px] font-semibold">Manual Upload</span>`;

    const fieldSyncRows = [
        nameMis ? `<label class="flex items-start gap-2.5 p-2.5 rounded-xl bg-card border border-border hover:border-blue-500/60 cursor-pointer">
            <input type="checkbox" id="casSyncName_${domKey}" data-cas-val="${escHtml(nameMis.cas_value)}" class="mt-0.5 rounded border-border bg-bg text-blue-500" />
            <div class="flex-1 min-w-0 text-[11px] space-y-0.5">
                <div class="font-semibold text-slate-100">Update Profile Display Name</div>
                <div class="text-slate-400">Profile: <b class="text-slate-200">${escHtml(nameMis.existing_value || '(Blank)')}</b> → CAS: <b class="text-emerald-300">${escHtml(nameMis.cas_value)}</b></div>
            </div>
        </label>` : '',
        emailMis ? `<label class="flex items-start gap-2.5 p-2.5 rounded-xl bg-card border border-border hover:border-blue-500/60 cursor-pointer">
            <input type="checkbox" id="casSyncEmail_${domKey}" data-cas-val="${escHtml(emailMis.cas_value)}" class="mt-0.5 rounded border-border bg-bg text-blue-500" />
            <div class="flex-1 min-w-0 text-[11px] space-y-0.5">
                <div class="font-semibold text-slate-100">Update Profile Email Address</div>
                <div class="text-slate-400">Profile: <b class="text-slate-200">${escHtml(emailMis.existing_value || '(Blank)')}</b> → CAS: <b class="text-emerald-300">${escHtml(emailMis.cas_value)}</b></div>
            </div>
        </label>` : '',
    ].filter(Boolean).join('');
    const panWarn = panMis ? `<div class="rounded-xl bg-rose-950/35 border border-rose-500/40 px-3 py-2 text-[11px] text-rose-200">
        <b>PAN Differs:</b> Existing Vault <code>${escHtml(panMis.existing_value)}</code> vs. CAS PDF <code>${escHtml(panMis.cas_value)}</code>
    </div>` : '';

    return `<div id="casReviewCard_${domKey}" class="bg-bg border border-amber-500/45 rounded-2xl p-3.5 space-y-3 text-xs">
        <div class="flex flex-wrap items-start justify-between gap-2">
            <div class="space-y-0.5 min-w-0">
                <div class="flex flex-wrap items-center gap-1.5">
                    <span class="font-bold text-sm text-slate-100">${escHtml(grp.investor_name || 'Unknown Investor')}</span>
                    ${grp.investor_pan ? `<span class="px-1.5 py-0.5 rounded bg-card border border-border font-mono text-[10px] text-slate-300">${escHtml(grp.investor_pan)}</span>` : ''}
                    ${srcBadge} ${priorBadge}
                </div>
                <div class="text-[11px] text-slate-400">${grp.investor_email ? `${escHtml(grp.investor_email)} • ` : ''}<b>${grp.batch_count}</b> file(s), <b>${grp.staged_tx_count}</b> staged txn(s) (${escHtml(grp.statement_from || '?')} → ${escHtml(grp.statement_to || '?')})</div>
            </div>
        </div>
        ${panWarn}
        ${fieldSyncRows ? `<div class="space-y-1.5"><div class="text-[10px] font-bold uppercase tracking-wider text-slate-400">Optional: Sync Your Profile (Check None, Either, or Both)</div>${fieldSyncRows}</div>` : ''}
        <div class="flex flex-wrap items-center justify-between gap-2 pt-2 border-t border-border/70">
            <div class="flex flex-wrap items-center gap-1.5">
                <button type="button" onclick="resolveUnifiedCasReview('${uid}', '${domKey}', 'import', 'pending', ${isModal})" class="px-3 py-1.5 rounded-xl bg-emerald-600/20 hover:bg-emerald-600/35 text-emerald-300 border border-emerald-500/45 font-semibold">Import Once</button>
                <button type="button" onclick="resolveUnifiedCasReview('${uid}', '${domKey}', 'import', 'allow', ${isModal})" class="px-3 py-1.5 rounded-xl bg-emerald-600 hover:bg-emerald-500 text-white font-semibold">Import &amp; Always Auto-Sync</button>
            </div>
            <div class="flex flex-wrap items-center gap-1.5">
                <button type="button" onclick="resolveUnifiedCasReview('${uid}', '${domKey}', 'discard', 'pending', ${isModal})" class="px-2.5 py-1.5 rounded-xl bg-card hover:bg-cardHover border border-border text-slate-300">Discard</button>
                <button type="button" onclick="resolveUnifiedCasReview('${uid}', '${domKey}', 'discard', 'reject', ${isModal})" class="px-2.5 py-1.5 rounded-xl bg-rose-600/20 hover:bg-rose-600/35 text-rose-300 border border-rose-500/40">Discard &amp; Auto-Reject Future</button>
            </div>
        </div>
    </div>`;
}
export async function resolveUnifiedCasReview(ruleKey, domKey, action, rememberPolicy, isModal = false) {
    const syncNameEl = document.getElementById(`casSyncName_${domKey}`);
    const syncEmailEl = document.getElementById(`casSyncEmail_${domKey}`);
    const wantName = action === 'import' && Boolean(syncNameEl?.checked);
    const wantEmail = action === 'import' && Boolean(syncEmailEl?.checked);
    if (wantName || wantEmail) {
        const profRes = await apiFetch('/api/auth/profile');
        if (profRes.ok) {
            const cur = await profRes.json();
            const nextName = wantName ? (syncNameEl.dataset.casVal || cur.display_name) : (cur.display_name || '');
            const nextEmail = wantEmail ? (syncEmailEl.dataset.casVal || cur.email) : (cur.email || '');
            const upd = await apiFetch('/api/auth/profile', {
                method: 'POST', headers: { 'Content-Type': 'application/json' },
                body: JSON.stringify({ display_name: nextName, email: nextEmail }),
            });
            if (upd.ok) {
                state.user.display_name = nextName;
                state.user.email = nextEmail;
                window.syncHeaderUserDisplay?.();
            }
        }
    }
    const res = await apiFetch('/api/cas/staged/resolve', {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ rule_key: ruleKey, action, remember_policy: rememberPolicy }),
    });
    const data = await res.json().catch(() => ({}));
    if (!res.ok) {
        showAppToast(data.error || 'Failed resolving CAS review', 'warn');
        return;
    }
    if (isModal) document.getElementById('casMismatchModal')?.classList.add('hidden');
    showAppToast(data.message || 'CAS review resolved.', action === 'import' ? 'success' : 'info');
    await window.refreshHitlHub?.();
    await window.loadCasImportHistory?.();
    if (action === 'import') {
        await loadDashboard();
        if ((data.pending_review_count || 0) > 0) await window.checkPendingTxReviews?.(true);
    }
}
