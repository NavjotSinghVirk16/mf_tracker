import { apiFetch, escHtml } from './api.js';
import { loadDashboard } from './overview.js';
import { setButtonBusy, showBoxSpinner } from './ui-spinner.js';

export async function loadCamsAutoSettings() {
    const res = await apiFetch('/api/cams-auto/settings');
    if (!res.ok) return;
    const d = await res.json();

    document.getElementById('camsAutoEnabled').checked = Boolean(d.enabled);
    document.getElementById('camsImapHost').value = d.imap_host || '';
    document.getElementById('camsImapPort').value = d.imap_port || '';
    document.getElementById('camsImapUser').value = d.imap_username || '';
    document.getElementById('camsImapMailbox').value = d.imap_mailbox || '';
    document.getElementById('camsUnseenOnly').checked = d.unseen_only !== false;
    document.getElementById('camsMaxEmails').value = d.max_emails_to_fetch || 1;
    syncMaxEmailsHint();
    document.getElementById('camsSubjectFilter').value = d.subject_filter || '';
    document.getElementById('camsPanInput').value = d.cams_pan || '';

    document.getElementById('camsAppPwd').placeholder = d.has_imap_app_password ? '•••••••• (Saved — leave blank to keep)' : 'IMAP App Password';
    document.getElementById('camsPdfPwd').placeholder = d.has_cas_pdf_password ? '•••••••• (Saved — leave blank to keep)' : 'PAN + DOB (e.g. ABCDE1234F01011990)';
    document.getElementById('camsVaultPwd').placeholder = d.has_vault_password ? '•••••••• (Saved — leave blank to keep)' : 'Required for background auto-polling';

    const statusEl = document.getElementById('camsLastSyncMeta');
    if (statusEl) {
        statusEl.textContent = d.last_sync_at
            ? `Last sync (${d.last_sync_at} UTC): ${d.last_sync_status || 'Done'}`
            : 'No automated IMAP sync run recorded yet.';
    }
}
export async function handleSaveCamsAuto(e) {
    e.preventDefault();
    const box = document.getElementById('camsAutoStatusBox');
    const btn = document.getElementById('btnSaveCamsAuto');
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
        vault_password: document.getElementById('camsVaultPwd').value.trim() || null,
    };
    setButtonBusy(btn, true, 'Saving...', 'Save CAMS Auto-Sync');
    try {
        const res = await apiFetch('/api/cams-auto/settings', {
            method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(payload),
        });
        if (!res.ok) throw new Error(await res.text() || 'Failed saving CAMS settings');
        ['camsAppPwd', 'camsPdfPwd', 'camsVaultPwd'].forEach(id => { document.getElementById(id).value = ''; });
        box.className = 'rounded-xl p-2.5 text-xs border bg-emerald-950/40 border-emerald-700/50 text-emerald-300';
        box.textContent = 'CAMS IMAP auto-sync settings encrypted and saved.';
        box.classList.remove('hidden');
        await loadCamsAutoSettings();
    } catch (err) {
        box.className = 'rounded-xl p-2.5 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
        box.textContent = err.message;
        box.classList.remove('hidden');
    } finally { setButtonBusy(btn, false, '', 'Save CAMS Auto-Sync'); }
}

export async function triggerCamsInboxSyncNow() {
    const box = document.getElementById('camsAutoStatusBox');
    const btn = document.getElementById('btnSyncCamsNow');
    setButtonBusy(btn, true, 'Scanning Inbox...', 'Sync Inbox Now');
    showBoxSpinner(box, 'Connecting to IMAP via TLS and scanning for unseen CAMS CAS PDFs...');
    try {
        const res = await apiFetch('/api/cams-auto/imap-sync', { method: 'POST' });
        if (!res.ok) throw new Error(await res.text() || 'IMAP sync failed');
        const rep = await res.json();
        const errTxt = (rep.errors && rep.errors.length) ? ` Errors: ${escHtml(rep.errors.join('; '))}` : '';
        box.className = 'rounded-xl p-2.5 text-xs border bg-emerald-950/40 border-emerald-700/50 text-emerald-300';
        box.innerHTML = `<b>IMAP Sync Complete:</b> Matched ${rep.emails_matched} email(s), imported <b>${rep.pdfs_processed}</b> CAS PDF(s).${errTxt}`;
        await loadCamsAutoSettings();
        if (rep.pdfs_processed > 0) await loadDashboard();
    } catch (err) {
        box.className = 'rounded-xl p-2.5 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
        box.textContent = err.message;
    } finally { setButtonBusy(btn, false, '', 'Sync Inbox Now'); }
}

export function syncMaxEmailsHint() {
    const n = Math.max(1, parseInt(document.getElementById('camsMaxEmails')?.value, 10) || 1);
    const el = document.getElementById('camsMaxEmailsHint');
    if (el) el.textContent = n === 1 ? 'Latest only' : `Last ${n} emails`;
}
