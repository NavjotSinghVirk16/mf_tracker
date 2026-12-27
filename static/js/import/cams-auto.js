import { apiFetch, escHtml, formatUtcToLocal } from '../core/index.js';
import { loadDashboard } from '../overview/index.js';
import { loadCasImportHistory } from './import.js';
import { setButtonBusy, showBoxSpinner } from '../core/index.js';

let pollCountdownTimer = null;
let pollTargetMs = null;
let hasSavedCasPdfPassword = false;

function formatDurationCompact(totalSecs) {
    const s = Math.max(0, Math.floor(totalSecs));
    const hrs = Math.floor(s / 3600);
    const mins = Math.floor((s % 3600) / 60);
    const secs = s % 60;
    if (hrs > 0) return `${hrs}h ${mins}m ${String(secs).padStart(2, '0')}s`;
    return `${mins}m ${String(secs).padStart(2, '0')}s`;
}

function startPollCountdown(autoEnabled, serverAllowed, nextInSecs, intervalSecs) {
    if (pollCountdownTimer) { clearInterval(pollCountdownTimer); pollCountdownTimer = null; }
    const hintEl = document.getElementById('camsBtnSyncHint');
    if (!hintEl) return;
    const pipePollMeta = document.getElementById('pipePollMeta');
    if (!serverAllowed) {
        hintEl.textContent = 'Background auto-polling disabled by server admin';
        if (pipePollMeta) pipePollMeta.textContent = 'Disabled by admin';
        return;
    }
    if (!autoEnabled) {
        hintEl.textContent = 'Auto-sync is OFF • Click above to scan manually';
        if (pipePollMeta) pipePollMeta.textContent = 'Manual scan mode';
        return;
    }
    if (nextInSecs == null) {
        hintEl.textContent = 'Background inbox scan currently in progress...';
        if (pipePollMeta) pipePollMeta.textContent = 'Scanning inbox now...';
        return;
    }

    const everyTxt = `every ${Math.max(1, Math.round((intervalSecs || 900) / 60))}m`;
    pollTargetMs = Date.now() + nextInSecs * 1000;
    const tick = () => {
        const el = document.getElementById('camsBtnSyncHint');
        const pEl = document.getElementById('pipePollMeta');
        if (!el || document.getElementById('section-import')?.classList.contains('hidden')) {
            clearInterval(pollCountdownTimer); pollCountdownTimer = null; return;
        }
        const rem = Math.ceil((pollTargetMs - Date.now()) / 1000);
        if (rem <= 0) {
            el.textContent = 'Scanning inbox now...';
            if (pEl) pEl.textContent = 'Scanning inbox now...';
            clearInterval(pollCountdownTimer); pollCountdownTimer = null;
            setTimeout(() => loadCamsAutoSettings(), 3000);
            return;
        }
        const msg = `Next scan in ${formatDurationCompact(rem)}`;
        el.textContent = `${msg} (${everyTxt})`;
        if (pEl) pEl.textContent = msg;
    };
    tick();
    pollCountdownTimer = setInterval(tick, 1000);
}

export function syncCamsAutoBadge() {
    const on = Boolean(document.getElementById('camsAutoEnabled')?.checked);
    const badge = document.getElementById('camsAutoBadgeText');
    const pipeBadge = document.getElementById('pipePollBadge');
    if (badge) {
        badge.textContent = on ? 'Auto: ON' : 'Auto: OFF';
        badge.className = on ? 'text-[11px] font-bold text-emerald-400' : 'text-[11px] text-slate-300';
    }
    if (pipeBadge) {
        pipeBadge.textContent = on ? 'Auto: ON' : 'Auto: OFF';
        pipeBadge.className = on
            ? 'px-2 py-0.5 rounded-full bg-emerald-500/15 text-emerald-300 border border-emerald-500/30 text-[10px] font-semibold shrink-0'
            : 'px-2 py-0.5 rounded-full bg-slate-800 text-slate-300 border border-border text-[10px] font-semibold shrink-0';
    }
}

export function toggleCamsAutomationDrawer() {
    const drawer = document.getElementById('camsAutomationDrawer');
    const chev = document.getElementById('camsDrawerChevron');
    if (!drawer) return;
    const open = drawer.classList.toggle('hidden') === false;
    if (chev) chev.textContent = open ? '▲' : '▼';
}

export async function loadCamsAutoSettings() {
    const [res, meRes, statsRes, browserRes, bSchedRes] = await Promise.all([
        apiFetch('/api/cams-auto/settings'),
        apiFetch('/api/auth/me').catch(() => null),
        apiFetch('/api/portfolio/stats').catch(() => null),
        apiFetch('/api/browser/status').catch(() => null),
        apiFetch('/api/browser/schedule').catch(() => null),
    ]);
    if (!res.ok) return;
    const d = await res.json();
    const me = meRes?.ok ? await meRes.json() : {};
    const stats = statsRes?.ok ? await statsRes.json() : {};
    const browserSt = browserRes?.ok ? await browserRes.json() : { enabled: false };
    const bSched = bSchedRes?.ok ? await bSchedRes.json() : { interval_days: 0 };
    const dbPan = (stats.folios || []).map(f => (f.pan || '').trim()).find(Boolean) || '';
    const dbEmail = (me.email || '').trim();

    const autoAllowed = Boolean(d.server_auto_enabled);
    const reqEnabled = Boolean(browserSt.enabled);
    document.getElementById('btnToggleCamsDrawer')?.classList.toggle('hidden', !autoAllowed);
    document.getElementById('btnRequestCamsCas')?.classList.toggle('hidden', !reqEnabled);
    document.getElementById('camsAutoReqIntervalWrap')?.classList.toggle('hidden', !reqEnabled);
    document.getElementById('pipeStepRequestCard')?.classList.toggle('hidden', !reqEnabled);
    const stripEl = document.getElementById('camsPipelineStrip');
    if (stripEl) {
        stripEl.classList.toggle('md:grid-cols-3', reqEnabled);
        stripEl.classList.toggle('md:grid-cols-2', !reqEnabled);
    }
    const ivDays = bSched.interval_days ?? 0;
    const reqDaysEl = document.getElementById('camsReqIntervalDays');
    if (reqDaysEl) reqDaysEl.value = ivDays;
    const pipeReqMeta = document.getElementById('pipeReqMeta');
    const pipeReqBadge = document.getElementById('pipeReqBadge');
    if (pipeReqMeta) {
        const hh = String(browserSt.request_ist_hour ?? 8).padStart(2, '0');
        const mm = String(browserSt.request_ist_minute ?? 0).padStart(2, '0');
        pipeReqMeta.textContent = ivDays > 0 ? `Every ${ivDays}d @ ${hh}:${mm} IST` : 'Manual trigger ready';
    }
    if (pipeReqBadge) {
        pipeReqBadge.textContent = ivDays > 0 ? 'Scheduled' : 'Manual';
    }
    if (!autoAllowed) {
        document.getElementById('camsAutomationDrawer')?.classList.add('hidden');
        document.getElementById('camsAutoEnabled').checked = false;
    } else {
        document.getElementById('camsAutoEnabled').checked = Boolean(d.enabled);
    }
    syncCamsAutoBadge();
    document.getElementById('camsImapHost').value = d.imap_host || '';
    document.getElementById('camsImapPort').value = d.imap_port || '';
    document.getElementById('camsImapUser').value = d.imap_username || dbEmail;
    document.getElementById('camsImapMailbox').value = d.imap_mailbox || '';
    document.getElementById('camsUnseenOnly').checked = d.unseen_only !== false;
    document.getElementById('camsMaxEmails').value = d.max_emails_to_fetch || 1;
    syncMaxEmailsHint();
    document.getElementById('camsSubjectFilter').value = d.subject_filter || '';
    document.getElementById('camsPanInput').value = d.cams_pan || dbPan;

    const autofilled = (!d.imap_username && Boolean(dbEmail)) || (!d.cams_pan && Boolean(dbPan));
    document.getElementById('camsAutofillBadge')?.classList.toggle('hidden', !autofilled);

    hasSavedCasPdfPassword = Boolean(d.has_cas_pdf_password);
    document.getElementById('camsAppPwd').placeholder = d.has_imap_app_password ? '•••••••• (Saved — leave blank to keep)' : 'IMAP App Password';
    document.getElementById('camsPdfPwd').placeholder = hasSavedCasPdfPassword ? '•••••••• (Saved — leave blank to keep)' : 'Password set on CAMS request form';

    const statusEl = document.getElementById('camsLastSyncMeta');
    const localTime = formatUtcToLocal(d.last_sync_at);
    if (statusEl) {
        statusEl.textContent = d.last_sync_at
            ? `Last sync (${localTime}): ${d.last_sync_status || 'Done'}`
            : 'No IMAP sync run recorded yet.';
    }
    startPollCountdown(Boolean(d.enabled), autoAllowed, d.next_poll_in_secs, d.poll_interval_secs);
}
async function persistCamsSettingsFromForm() {
    const payload = {
        enabled: document.getElementById('camsAutoEnabled').checked,
        imap_host: document.getElementById('camsImapHost').value.trim(),
        imap_port: parseInt(document.getElementById('camsImapPort').value, 10) || 993,
        imap_username: document.getElementById('camsImapUser').value.trim(),
        imap_app_password: document.getElementById('camsAppPwd').value.trim() || null,
        imap_mailbox: document.getElementById('camsImapMailbox').value.trim() || 'INBOX',
        unseen_only: document.getElementById('camsUnseenOnly').checked,
        max_emails_to_fetch: Math.max(1, parseInt(document.getElementById('camsMaxEmails').value, 10) || 1),
        subject_filter: document.getElementById('camsSubjectFilter').value.trim() || null,
        cams_pan: document.getElementById('camsPanInput').value.trim().toUpperCase(),
        cas_pdf_password: document.getElementById('camsPdfPwd').value.trim() || null,
    };
    const reqDays = Math.max(0, parseInt(document.getElementById('camsReqIntervalDays')?.value, 10) || 0);
    const res = await apiFetch('/api/cams-auto/settings', {
        method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(payload),
    });
    if (!res.ok) throw new Error(await res.text() || 'Failed saving CAMS settings');
    if (!document.getElementById('camsAutoReqIntervalWrap')?.classList.contains('hidden')) {
        const bRes = await apiFetch('/api/browser/schedule', {
            method: 'POST', headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ interval_days: reqDays }),
        });
        if (!bRes.ok) throw new Error(await bRes.text() || 'Failed saving CAS request schedule');
    }
    ['camsAppPwd', 'camsPdfPwd'].forEach(id => { document.getElementById(id).value = ''; });
}

export async function handleSaveCamsAuto(e) {
    e.preventDefault();
    const box = document.getElementById('camsAutoStatusBox');
    const btn = document.getElementById('btnSaveCamsAuto');
    setButtonBusy(btn, true, 'Saving...', 'Save Settings');
    try {
        await persistCamsSettingsFromForm();
        box.className = 'rounded-xl p-2.5 text-xs border bg-emerald-950/40 border-emerald-700/50 text-emerald-300';
        box.textContent = 'IMAP & CAMS sync settings encrypted and saved.';
        box.classList.remove('hidden');
        await loadCamsAutoSettings();
    } catch (err) {
        box.className = 'rounded-xl p-2.5 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
        box.textContent = err.message;
        box.classList.remove('hidden');
    } finally { setButtonBusy(btn, false, '', 'Save Settings'); }
}

export async function triggerCamsInboxSyncNow() {
    const box = document.getElementById('camsAutoStatusBox');
    const btn = document.getElementById('btnSyncCamsNow');
    setButtonBusy(btn, true, 'Saving & Scanning...', 'Save & Sync Now');
    showBoxSpinner(box, 'Saving settings and scanning IMAP inbox for CAMS CAS PDFs...');
    try {
        if (document.getElementById('camsImapUser').value.trim()) {
            await persistCamsSettingsFromForm();
        }
        const res = await apiFetch('/api/cams-auto/imap-sync', { method: 'POST' });
        const raw = await res.text();
        let parsed = null;
        try { parsed = JSON.parse(raw); } catch { }
        if (!res.ok) {
            if (raw.trimStart().startsWith('<')) {
                throw new Error(`Upstream proxy error (HTTP ${res.status}). Check mf_tracker container logs.`);
            }
            throw new Error(parsed?.error || raw || `IMAP sync failed (HTTP ${res.status})`);
        }
        const rep = parsed || JSON.parse(raw);
        const errTxt = (rep.errors && rep.errors.length) ? ` Errors: ${escHtml(rep.errors.join('; '))}` : '';
        box.className = 'rounded-xl p-2.5 text-xs border bg-emerald-950/40 border-emerald-700/50 text-emerald-300';
        box.innerHTML = `<b>IMAP Sync Complete:</b> Matched ${rep.emails_matched} email(s), processed <b>${rep.pdfs_processed}</b> PDF(s) — parsed <b>${rep.total_parsed || 0}</b> txn(s) (<b>${rep.inserted_count || 0}</b> new, ${rep.skipped_duplicates || 0} duplicates skipped).${errTxt}`;
        box.classList.remove('hidden');
        await loadCamsAutoSettings();
        await loadCasImportHistory();
        if (rep.pdfs_processed > 0) await loadDashboard();
    } catch (err) {
        box.className = 'rounded-xl p-2.5 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
        box.textContent = err.message;
        box.classList.remove('hidden');
    } finally { setButtonBusy(btn, false, '', 'Save & Sync Inbox Now'); }
}

export function syncMaxEmailsHint() {
    const n = Math.max(1, parseInt(document.getElementById('camsMaxEmails')?.value, 10) || 1);
    const el = document.getElementById('camsMaxEmailsHint');
    if (el) el.textContent = n === 1 ? 'Latest only' : `Last ${n} emails`;
}

export async function triggerCamsCasRequest() {
    const box = document.getElementById('camsAutoStatusBox');
    const btn = document.getElementById('btnRequestCamsCas');
    const email = document.getElementById('camsImapUser').value.trim();
    const pan = document.getElementById('camsPanInput').value.trim().toUpperCase();
    const pdf_password = document.getElementById('camsPdfPwd').value.trim();
    if (!email || pan.length !== 10 || (!pdf_password && !hasSavedCasPdfPassword)) {
        box.className = 'rounded-xl p-2.5 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
        box.textContent = 'Please enter your Email, 10-character PAN, and CAS PDF Password first.';
        box.classList.remove('hidden');
        return;
    }
    setButtonBusy(btn, true, 'Requesting CAS...', 'Request New CAS');
    showBoxSpinner(box, 'Submitting Detailed CAS request on CAMS portal...');
    try {
        if (email) await persistCamsSettingsFromForm();
        const res = await apiFetch('/api/browser/cams-cas-request', {
            method: 'POST', headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ email, pan, pdf_password }),
        });
        const data = await res.json().catch(() => ({}));
        if (!res.ok) throw new Error(data.error || `CAS request failed (HTTP ${res.status})`);
        if (data.submitted) await loadCamsAutoSettings();
        box.className = 'rounded-xl p-2.5 text-xs border bg-emerald-950/40 border-emerald-700/50 text-emerald-300';
        box.textContent = data.submitted
            ? `${data.message} Auto-IMAP fetch scheduled in 5 minutes.`
            : (data.message || 'CAMS CAS request completed.');
        box.classList.remove('hidden');
    } catch (err) {
        box.className = 'rounded-xl p-2.5 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
        box.textContent = err.message;
        box.classList.remove('hidden');
    } finally { setButtonBusy(btn, false, '', 'Request New CAS'); }
}
