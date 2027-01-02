import { apiFetch, escHtml, formatUtcToLocal, formatServerWallClockToLocal, localTodayIso, showAppToast, state, syncDatePickerBounds } from '../core/index.js';
import { loadDashboard } from '../overview/index.js';
import { loadCasImportHistory } from './import.js';
import { setButtonBusy, showBoxSpinner } from '../core/index.js';

let pollCountdownTimer = null;
let pollTargetMs = null;
let hasSavedCasPdfPassword = false;
let hasSavedImapAppPassword = false;
let portalBackendAvailable = false;
let minReqIntervalDays = 7;
let lastNonZeroReqDays = 7;
let rememberedAutoGenOn = false;
let imapDrawerExpanded = false;
let postRequestRetryDelays = Array.of(300, 180, 420);

function isImapReady() {
    const email = (document.getElementById('camsImapUser')?.value || '').trim();
    const host = (document.getElementById('camsImapHost')?.value || '').trim();
    const typedPwd = (document.getElementById('camsAppPwd')?.value || '').trim();
    return Boolean(email && host && (hasSavedImapAppPassword || typedPwd));
}

export function onAutoGenToggleChange(checked) {
    rememberedAutoGenOn = Boolean(checked);
    const daysEl = document.getElementById('camsReqIntervalDays');
    if (daysEl) {
        const cur = parseInt(daysEl.value, 10) || 0;
        if (cur > 0) lastNonZeroReqDays = cur;
        if (checked && cur <= 0) daysEl.value = lastNonZeroReqDays;
    }
    syncCamsAutoBadge(checked);
}

const IMAP_PROVIDERS = {
    gmail: { host: 'imap.gmail.com', port: 993, domains: ['gmail.com', 'googlemail.com'], url: 'https://myaccount.google.com/apppasswords', linkText: 'Google App Password ↗', note: 'Enable 2-Step Verification and generate a 16-character Google App Password.' },
    yahoo: { host: 'imap.mail.yahoo.com', port: 993, domains: ['yahoo.com', 'yahoo.co.in', 'ymail.com'], url: 'https://login.yahoo.com/myaccount/security', linkText: 'Yahoo App Password ↗', note: 'Open Yahoo Account Security -> Generate app password.' },
    outlook: { host: 'outlook.office365.com', port: 993, domains: ['outlook.com', 'hotmail.com', 'live.com', 'msn.com'], url: 'https://account.live.com/proofs/manage/additional', linkText: 'Microsoft Security / OAuth Info ↗', note: 'Note: Microsoft personal Outlook/Live accounts require OAuth2 (Modern Auth) and block basic IMAP passwords; consider forwarding CAMS emails to Gmail/Zoho or using Microsoft 365 with IMAP enabled.' },
    zoho: { host: 'imap.zoho.in', port: 993, domains: ['zoho.com', 'zoho.in', 'zohomail.in'], url: 'https://accounts.zoho.in/home#security/security_pwd', linkText: 'Zoho App Password ↗', note: 'Enable IMAP in Zoho Mail settings; if 2FA is active, generate an Application-Specific Password.' },
    icloud: { host: 'imap.mail.me.com', port: 993, domains: ['icloud.com', 'me.com', 'mac.com'], url: 'https://account.apple.com/account/manage', linkText: 'Apple App-Specific Password ↗', note: 'Sign in to Apple Account -> Sign-In and Security -> App-Specific Passwords.' },
    aol: { host: 'imap.aol.com', port: 993, domains: ['aol.com'], url: 'https://login.aol.com/myaccount/security', linkText: 'AOL App Password ↗', note: 'Open AOL Account Security -> Generate app password.' },
    rediff: { host: 'imap.rediffmailpro.com', port: 993, domains: ['rediffmail.com', 'rediff.com'], url: 'https://mail.rediff.com', linkText: 'Rediffmail Settings ↗', note: 'Use your Rediffmail password (requires Rediffmail Pro / POP-IMAP access enabled).' },
    custom: { host: '', port: 993, domains: [], url: '', linkText: '', note: 'Enter your mail server IMAP hostname, TLS port (usually 993), and mailbox or app password.' },
};




function syncProviderUi(key) {
    const p = IMAP_PROVIDERS[key] || IMAP_PROVIDERS.custom;
    const sel = document.getElementById('camsProviderPreset');
    if (sel) sel.value = key;
    const lnk = document.getElementById('camsProviderHelpLink');
    if (lnk) {
        lnk.classList.toggle('hidden', !p.url);
        if (p.url) { lnk.href = p.url; lnk.textContent = p.linkText; }
    }
    const hint = document.getElementById('camsProviderHintBox');
    if (hint) {
        const aHtml = p.url ? `<a href="${p.url}" target="_blank" rel="noopener noreferrer" class="text-blue-400 hover:underline font-semibold shrink-0">${p.linkText}</a>` : '';
        hint.innerHTML = `<span>${escHtml(p.note)}</span>${aHtml}`;
    }
}

export function applyImapProviderPreset(key) {
    const p = IMAP_PROVIDERS[key] || IMAP_PROVIDERS.custom;
    const hEl = document.getElementById('camsImapHost');
    const pEl = document.getElementById('camsImapPort');
    if (hEl && p.host) hEl.value = p.host;
    if (pEl && p.port) pEl.value = p.port;
    syncProviderUi(key);
}

export function onImapEmailChange(email) {
    const dom = (email || '').trim().toLowerCase().split('@')[1] || '';
    if (!dom) return;
    const found = Object.entries(IMAP_PROVIDERS).find(([, v]) => v.domains.includes(dom));
    if (found) applyImapProviderPreset(found[0]);
}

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

export function syncCamsAutoBadge(explicitAutoGen) {
    const on = Boolean(document.getElementById('camsAutoEnabled')?.checked);
    const imapOk = isImapReady();
    const canAutoReq = portalBackendAvailable && imapOk && on;
    const daysEl = document.getElementById('camsReqIntervalDays');
    const autoGenChk = document.getElementById('camsAutoGenToggle');
    const rawDays = Math.max(0, parseInt(daysEl?.value, 10) || 0);
    if (rawDays > 0) lastNonZeroReqDays = rawDays;
    const wantOn = typeof explicitAutoGen === 'boolean' ? explicitAutoGen : rememberedAutoGenOn;
    if (autoGenChk) { autoGenChk.disabled = !canAutoReq; autoGenChk.checked = canAutoReq && wantOn && rawDays > 0; }
    if (daysEl) daysEl.disabled = !(canAutoReq && autoGenChk?.checked);
    const reqDays = (canAutoReq && autoGenChk?.checked) ? rawDays : 0;
    const tag = document.getElementById('camsPortalUnavailTag');
    if (tag) {
        tag.classList.toggle('hidden', canAutoReq);
        tag.textContent = !portalBackendAvailable ? 'Not yet available' : (!imapOk ? 'Setup IMAP below first' : 'Enable Auto-Scan first');
    }
    const pollPill = document.getElementById('camsPollStatusPill');
    if (pollPill) {
        pollPill.textContent = on ? 'Poll: ON' : 'Poll: OFF';
        pollPill.className = on ? 'px-2 py-0.5 rounded-full bg-emerald-500/15 text-emerald-300 border border-emerald-500/30 text-[10px] font-semibold' : 'px-2 py-0.5 rounded-full bg-slate-800 text-slate-300 border border-border text-[10px] font-semibold';
    }
    const portalPill = document.getElementById('camsPortalStatusPill');
    if (portalPill) {
        portalPill.textContent = !portalBackendAvailable ? 'Portal: N/A' : (!imapOk ? 'Portal: Need IMAP' : (reqDays > 0 ? `Portal: ${reqDays}d` : 'Portal: OFF'));
        portalPill.className = !canAutoReq ? 'px-2 py-0.5 rounded-full bg-slate-800 text-slate-400 border border-border text-[10px] font-semibold' : (reqDays > 0 ? 'px-2 py-0.5 rounded-full bg-indigo-500/15 text-indigo-300 border border-indigo-500/30 text-[10px] font-semibold' : 'px-2 py-0.5 rounded-full bg-slate-800 text-slate-300 border border-border text-[10px] font-semibold');
    }
    const pipeBadge = document.getElementById('pipePollBadge');
    if (pipeBadge) {
        pipeBadge.textContent = on ? 'Auto: ON' : 'Auto: OFF';
        pipeBadge.className = on
            ? 'px-2 py-0.5 rounded-full bg-emerald-500/15 text-emerald-300 border border-emerald-500/30 text-[10px] font-semibold shrink-0'
            : 'px-2 py-0.5 rounded-full bg-slate-800 text-slate-300 border border-border text-[10px] font-semibold shrink-0';
    }
}

function applyImapDrawerState() {
    const drawer = document.getElementById('camsAutomationDrawer');
    const chev = document.getElementById('camsDrawerChevron');
    if (drawer) drawer.classList.toggle('hidden', !imapDrawerExpanded);
    if (chev) chev.textContent = imapDrawerExpanded ? '▲' : '▼';
}

export function toggleCamsAutomationDrawer() {
    imapDrawerExpanded = !imapDrawerExpanded;
    applyImapDrawerState();
}

export function validateCamsReqDates() {
    const fromEl = document.getElementById('camsReqFromDate');
    const toEl = document.getElementById('camsReqToDate');
    const errEl = document.getElementById('camsReqDateErr');
    const today = localTodayIso();
    const minBound = state.uiConfig?.min_from_date || '';
    if (fromEl) { if (minBound) fromEl.min = minBound; fromEl.max = (toEl?.value && toEl.value <= today) ? toEl.value : today; }
    if (toEl) { toEl.min = (fromEl?.value && (!minBound || fromEl.value >= minBound)) ? fromEl.value : minBound; toEl.max = today; }
    const fVal = (fromEl?.value || '').trim();
    const tVal = (toEl?.value || '').trim();
    let msg = '';
    if (minBound && fVal && fVal < minBound) msg = `From Date cannot be earlier than ${minBound}.`;
    else if (fVal && fVal > today) msg = `From Date cannot be after today (${today}).`;
    else if (minBound && tVal && tVal < minBound) msg = `To Date cannot be earlier than ${minBound}.`;
    else if (tVal && tVal > today) msg = `To Date cannot be after today (${today}).`;
    else if (fVal && tVal && fVal > tVal) msg = 'From Date cannot be after To Date.';
    if (errEl) {
        errEl.textContent = msg;
        errEl.classList.toggle('hidden', !msg);
    }
    return !msg;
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
    portalBackendAvailable = Boolean(browserSt.enabled);
    if (Array.isArray(browserSt.post_request_retry_delays_secs) && browserSt.post_request_retry_delays_secs.length) {
        postRequestRetryDelays = browserSt.post_request_retry_delays_secs;
    }
    if (browserSt.min_from_date) state.uiConfig = { ...state.uiConfig, min_from_date: browserSt.min_from_date };
    const reqEnabled = portalBackendAvailable;
    syncDatePickerBounds();
    validateCamsReqDates();
    document.getElementById('camsManualReqFrame')?.classList.toggle('hidden', !reqEnabled);
    document.getElementById('btnRequestCamsCas')?.classList.toggle('hidden', !reqEnabled);
    document.getElementById('camsPortalUnavailTag')?.classList.toggle('hidden', reqEnabled);
    document.getElementById('pipeStepRequestCard')?.classList.toggle('hidden', !reqEnabled);
    const stripEl = document.getElementById('camsPipelineStrip');
    if (stripEl) {
        stripEl.classList.toggle('md:grid-cols-3', reqEnabled);
        stripEl.classList.toggle('md:grid-cols-2', !reqEnabled);
    }
    minReqIntervalDays = Math.max(1, bSched.min_interval_days ?? 7);
    if (lastNonZeroReqDays < minReqIntervalDays) lastNonZeroReqDays = minReqIntervalDays;
    const rawSavedDays = Math.max(0, bSched.interval_days ?? 0);
    if (rawSavedDays >= minReqIntervalDays) lastNonZeroReqDays = rawSavedDays;
    rememberedAutoGenOn = reqEnabled && (bSched.enabled ?? (rawSavedDays > 0)) && rawSavedDays > 0;
    const ivDays = rememberedAutoGenOn ? Math.max(rawSavedDays, minReqIntervalDays) : 0;
    const reqDaysEl = document.getElementById('camsReqIntervalDays');
    if (reqDaysEl) {
        reqDaysEl.min = String(minReqIntervalDays);
        reqDaysEl.value = rawSavedDays >= minReqIntervalDays ? rawSavedDays : lastNonZeroReqDays;
    }
    const autoGenChk = document.getElementById('camsAutoGenToggle');
    if (autoGenChk) autoGenChk.checked = rememberedAutoGenOn;
    const pipeReqMeta = document.getElementById('pipeReqMeta');
    const pipeReqBadge = document.getElementById('pipeReqBadge');
    if (pipeReqMeta) {
        const schedTxt = bSched.next_scheduled_at
            ? `Next: ${formatUtcToLocal(bSched.next_scheduled_at)} (${ivDays}d)`
            : `Every ${ivDays}d @ ${formatServerWallClockToLocal(browserSt.request_ist_hour ?? 8, browserSt.request_ist_minute ?? 0, browserSt.server_tz || 'Asia/Kolkata')}`;
        pipeReqMeta.textContent = ivDays > 0 ? schedTxt : (bSched.last_status || 'Manual trigger ready');
    }
    if (pipeReqBadge) {
        pipeReqBadge.textContent = bSched.next_retry_at ? `Retry #${(bSched.failed_attempts || 0) + 1}` : (ivDays > 0 ? 'Scheduled' : 'Manual');
    }

    const autoScanChk = document.getElementById('camsAutoEnabled');
    if (autoScanChk) { autoScanChk.disabled = !autoAllowed; autoScanChk.checked = autoAllowed && Boolean(d.enabled); }
    const hostVal = d.imap_host || '';
    const userVal = d.imap_username || dbEmail;
    const matchedKey = Object.entries(IMAP_PROVIDERS).find(([, v]) => v.host && v.host.toLowerCase() === hostVal.toLowerCase())?.[0] || (hostVal ? 'custom' : 'gmail');
    document.getElementById('camsImapHost').value = hostVal;
    document.getElementById('camsImapPort').value = d.imap_port || '';
    document.getElementById('camsImapUser').value = userVal;
    hasSavedImapAppPassword = Boolean(d.has_imap_app_password);
    const sumTag = document.getElementById('camsImapSummaryTag');
    if (sumTag) sumTag.textContent = hasSavedImapAppPassword ? `(${hostVal || 'Configured'})` : '(Setup required)';
    applyImapDrawerState();
    syncProviderUi(matchedKey);
    syncCamsAutoBadge();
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
    const autoGenOn = Boolean(document.getElementById('camsAutoGenToggle')?.checked);
    const rawDaysIn = parseInt(document.getElementById('camsReqIntervalDays')?.value, 10) || lastNonZeroReqDays;
    if (portalBackendAvailable && autoGenOn && rawDaysIn < minReqIntervalDays) {
        throw new Error(`Minimum CAS request interval for your account is ${minReqIntervalDays} day(s).`);
    }
    const savedDaysVal = Math.max(minReqIntervalDays, rawDaysIn);

    const res = await apiFetch('/api/cams-auto/settings', {
        method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(payload),
    });
    if (!res.ok) throw new Error(await res.text() || 'Failed saving CAMS settings');
    if (portalBackendAvailable) {
        const bRes = await apiFetch('/api/browser/schedule', {
            method: 'POST', headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ enabled: autoGenOn, interval_days: savedDaysVal }),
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

export async function autoSaveCamsSection1() {
    const email = (document.getElementById('camsImapUser')?.value || '').trim();
    if (!email) return;
    try {
        await persistCamsSettingsFromForm();
        showAppToast('CAMS sync settings saved.', 'success');
        await loadCamsAutoSettings();
    } catch (err) {
        showAppToast(err?.message || 'Failed saving CAMS settings', 'warn');
    }
}

export async function triggerCamsInboxSyncNow(btnId = 'btnSyncCamsNow', idleLabel = 'Sync Inbox Now') {
    const box = document.getElementById('camsAutoStatusBox');
    const isSaveFlow = btnId === 'btnSaveImapAndSync';
    if (!isSaveFlow && !hasSavedImapAppPassword) {
        imapDrawerExpanded = true;
        applyImapDrawerState();
        box.className = 'rounded-xl p-2.5 text-xs border bg-amber-950/40 border-amber-700/50 text-amber-200';
        box.textContent = 'IMAP server & App Password are not saved yet. Complete Section 2 below and click "Save IMAP & Sync Now".';
        box.classList.remove('hidden');
        return;
    }
    const btn = document.getElementById(btnId) || document.getElementById('btnSyncCamsNow');
    const otherBtn = document.getElementById(isSaveFlow ? 'btnSyncCamsNow' : 'btnSaveImapAndSync');
    const busyLabel = isSaveFlow ? 'Saving IMAP & Scanning...' : 'Scanning Inbox...';
    setButtonBusy(btn, true, busyLabel, idleLabel);
    if (otherBtn) { otherBtn.disabled = true; otherBtn.classList.add('opacity-60', 'cursor-not-allowed'); }
    showBoxSpinner(box, isSaveFlow ? 'Saving IMAP settings and scanning inbox for CAMS CAS PDFs...' : 'Scanning IMAP inbox for CAMS CAS PDFs...');
    try {
        if (isSaveFlow) {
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
    } finally {
        setButtonBusy(btn, false, '', idleLabel);
        if (otherBtn) { otherBtn.disabled = false; otherBtn.classList.remove('opacity-60', 'cursor-not-allowed'); }
    }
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
    const from_date = (document.getElementById('camsReqFromDate')?.value || '').trim() || null;
    const to_date = (document.getElementById('camsReqToDate')?.value || '').trim() || null;
    const dry_run = Boolean(document.getElementById('camsReqDryRun')?.checked);
    if (!validateCamsReqDates()) {
        box.className = 'rounded-xl p-2.5 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
        box.textContent = document.getElementById('camsReqDateErr')?.textContent || 'Please fix the CAS statement date range.';
        box.classList.remove('hidden');
        return;
    }
    if (!isImapReady()) {
        box.className = 'rounded-xl p-2.5 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
        box.textContent = 'Please configure and save your IMAP Server & App Password first so CAS statements can be received.';
        box.classList.remove('hidden');
        return;
    }
    if (!email || pan.length !== 10 || (!pdf_password && !hasSavedCasPdfPassword)) {
        box.className = 'rounded-xl p-2.5 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
        box.textContent = 'Please enter your Email, 10-character PAN, and CAS PDF Password first.';
        box.classList.remove('hidden');
        return;
    }
    setButtonBusy(btn, true, dry_run ? 'Running Dry Run...' : 'Requesting CAS...', 'Request New CAS');
    showBoxSpinner(box, dry_run ? 'Running CAMS portal dry run (screenshot only)...' : 'Submitting Detailed CAS request on CAMS portal...');
    try {
        if (email) await persistCamsSettingsFromForm();
        const res = await apiFetch('/api/browser/cams-cas-request', {
            method: 'POST', headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ email, pan, pdf_password, from_date, to_date, dry_run }),
        });
        const data = await res.json().catch(() => ({}));
        if (!res.ok) throw new Error(data.error || `CAS request failed (HTTP ${res.status})`);
        if (data.submitted) await loadCamsAutoSettings();
        let cumMins = 0;
        const retryLabels = postRequestRetryDelays.map(s => {
            cumMins += Math.max(1, Math.round(Number(s) / 60));
            return `${cumMins}m`;
        }).join(', ');
        box.className = 'rounded-xl p-2.5 text-xs border bg-emerald-950/40 border-emerald-700/50 text-emerald-300';
        box.textContent = data.submitted
            ? `${data.message} Auto-IMAP fetch scheduled at ${retryLabels || '5m'}.`
            : (data.message || 'CAMS CAS request completed.');
        box.classList.remove('hidden');
    } catch (err) {
        box.className = 'rounded-xl p-2.5 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
        box.textContent = err.message;
        box.classList.remove('hidden');
    } finally { setButtonBusy(btn, false, '', 'Request New CAS'); }
}
