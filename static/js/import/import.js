import { apiFetch, escHtml, formatUtcToLocal, isReadOnlyView } from '../core/index.js';
import { loadDashboard } from '../overview/index.js';
import { setButtonBusy, showBoxSpinner } from '../core/index.js';
import { buildUnifiedCasReviewCardHtml } from '../ledger/cas-review.js';

function setCasDropHighlight(active) {
    const card = document.getElementById('casDropCard');
    if (!card) return;
    card.classList.toggle('border-blue-500', active);
    card.classList.toggle('bg-blue-950/20', active);
    card.classList.toggle('ring-2', active);
    card.classList.toggle('ring-blue-500/40', active);
}

export function handleCasDragOver(e) {
    e.preventDefault();
    if (isReadOnlyView()) return;
    if (e.dataTransfer) e.dataTransfer.dropEffect = 'copy';
    setCasDropHighlight(true);
}

export function handleCasDragLeave(e) {
    const card = document.getElementById('casDropCard');
    if (card && e.relatedTarget && card.contains(e.relatedTarget)) return;
    setCasDropHighlight(false);
}

export function handleCasFileDrop(e) {
    e.preventDefault();
    setCasDropHighlight(false);
    if (isReadOnlyView()) return;
    const files = e.dataTransfer?.files;
    const input = document.getElementById('casFileInput');
    if (!files?.length || !input) return;
    const pdf = Array.from(files).find(f => f.type === 'application/pdf' || f.name.toLowerCase().endsWith('.pdf'));
    if (!pdf) {
        const resBox = document.getElementById('casUploadResult');
        if (resBox) {
            resBox.className = 'rounded-xl p-3 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
            resBox.textContent = 'Please drop a valid .pdf CAS statement.';
            resBox.classList.remove('hidden');
        }
        return;
    }
    const dt = new DataTransfer();
    dt.items.add(pdf);
    input.files = dt.files;
}

const EXPORT_XLSX_IDLE_HTML = `<svg class="w-3.5 h-3.5 shrink-0" fill="none" stroke="currentColor" stroke-width="2.2" viewBox="0 0 24 24"><path stroke-linecap="round" stroke-linejoin="round" d="M3 16.5v2.25A2.25 2.25 0 005.25 21h13.5A2.25 2.25 0 0021 18.75V16.5M16.5 12L12 16.5m0 0L7.5 12m4.5 4.5V3" /></svg><span>.XLSX</span>`;

export async function exportExcel() {
    const btn = document.getElementById('btnExportXlsx');
    setButtonBusy(btn, true, 'Generating...', EXPORT_XLSX_IDLE_HTML);
    try {
        const res = await apiFetch('/api/export/xlsx');
        if (!res.ok) throw new Error('Export failed');
        const blob = await res.blob();
        const url = URL.createObjectURL(blob);
        const a = document.createElement('a');
        a.href = url;
        a.download = `mf_portfolio_ledger_${new Date().toISOString().slice(0, 10)}.xlsx`;
        a.click();
        URL.revokeObjectURL(url);
    } finally {
        setButtonBusy(btn, false, '', EXPORT_XLSX_IDLE_HTML);
    }
}

let pendingCasFile = null;
let pendingCasPwd = '';

export function closeCasNoticeModal() {
    document.getElementById('casNoticeModal')?.classList.add('hidden');
}

function openCasNoticeModal(title, html, isError = false) {
    const tEl = document.getElementById('casNoticeTitle');
    const bEl = document.getElementById('casNoticeBody');
    if (tEl) {
        tEl.textContent = title;
        tEl.className = `text-base font-bold ${isError ? 'text-rose-400' : 'text-amber-300'}`;
    }
    if (bEl) bEl.innerHTML = html;
    document.getElementById('casNoticeModal')?.classList.remove('hidden');
}

function clearCasUploadInputs() {
    const fileInput = document.getElementById('casFileInput');
    const pwdInput = document.getElementById('casPdfPass');
    if (fileInput) fileInput.value = '';
    if (pwdInput) pwdInput.value = '';
}

export async function handleCasUpload(e, confirmMismatch = false) {
    if (e) e.preventDefault();
    if (isReadOnlyView()) {
        alert('CAS imports are disabled while viewing a shared portfolio. Return to your own vault first.');
        return;
    }
    const btn = document.getElementById('casUploadBtn');
    const resBox = document.getElementById('casUploadResult');
    const fileInput = document.getElementById('casFileInput');
    const pwdInput = document.getElementById('casPdfPass');
    const file = confirmMismatch ? pendingCasFile : fileInput?.files?.[0];
    const pwd = confirmMismatch ? pendingCasPwd : (pwdInput?.value.trim() || '');
    if (!file) return;

    const formData = new FormData();
    formData.append('file', file);
    if (pwd) formData.append('password', pwd);
    if (confirmMismatch) formData.append('confirm_mismatch', 'true');

    setButtonBusy(btn, true, 'Parsing & Importing CAS...', 'Upload & Reconcile CAS');
    showBoxSpinner(resBox, 'Decrypting PDF, parsing transactions, and reconciling units... Please wait.');

    let awaitingConfirm = false;
    try {
        const res = await apiFetch('/api/cas/upload', { method: 'POST', body: formData });
        const data = await res.json();
        if (!res.ok) throw new Error(data.error || 'CAS upload failed');
        if (data.auto_rejected_investor) {
            resBox.className = 'rounded-xl p-3.5 text-xs border bg-amber-950/40 border-amber-700/50 text-amber-200';
            resBox.innerHTML = `<b>Auto-Rejected:</b> CAS for <b>${escHtml(data.auto_rejected_investor)}</b> matched your Auto-Reject rule in Settings → Profile.`;
            resBox.classList.remove('hidden');
            return;
        }
        if (data.requires_confirmation && data.staged_group) {
            resBox.classList.add('hidden');
            document.getElementById('casMismatchList').innerHTML = buildUnifiedCasReviewCardHtml(data.staged_group, { isModal: true });
            document.getElementById('casMismatchModal')?.classList.remove('hidden');
            await window.refreshHitlHub?.();
            return;
        }

        const histHtml = (data.missing_history || []).length > 0
            ? `<div class="rounded-xl bg-sky-950/40 border border-sky-700/40 p-3 text-sky-200 space-y-1">
                <div class="font-semibold">Partial CAS History (${data.missing_history.length} fund(s)):</div>
                <div class="text-slate-300">Value &amp; Cost are exact; XIRR &amp; Tax Harvesting await earlier statements.</div>
                ${data.missing_history.map(m => `<div>• ${escHtml(m.fund_name)} (${escHtml(m.folio_no)}): Opening <b>${m.opening_units.toFixed(3)}u</b>${m.is_gap_redemption ? ' <span class="text-amber-300 font-semibold">(unrecorded redemption in gap)</span>' : ''}</div>`).join('')}
               </div>`
            : '';
        const warnHtml = (data.reconciliation_warnings || []).length > 0
            ? `<div class="rounded-xl bg-amber-950/40 border border-amber-700/40 p-3 text-amber-200 space-y-1">
                <div class="font-semibold">Unit Discrepancies (${data.reconciliation_warnings.length}):</div>
                ${data.reconciliation_warnings.map(w => `<div>• ${escHtml(w.fund_name)} (${escHtml(w.folio_no)}): Calc <b>${w.calculated_units}</b> vs CAS <b>${w.cas_printed_balance}</b></div>`).join('')}
               </div>`
            : '';
        resBox.className = 'rounded-xl p-3.5 text-xs border bg-emerald-950/40 border-emerald-700/50 text-emerald-300';
        resBox.innerHTML = `<b>CAS Imported:</b> ${data.inserted_count} new transaction(s) added (${data.total_parsed} parsed, ${data.skipped_duplicates} duplicates skipped).`;
        if (histHtml || warnHtml) openCasNoticeModal('CAS Import Notices', `${histHtml}${warnHtml}`, false);
        await loadCasImportHistory();
        await loadDashboard();
        if ((data.pending_review_count || 0) > 0) await window.checkPendingTxReviews?.(true);
    } catch (err) {
        resBox.classList.add('hidden');
        openCasNoticeModal('CAS Upload Failed', `<div class="rounded-xl bg-red-950/40 border border-red-700/50 p-3 text-red-200">${escHtml(err.message)}</div>`, true);
    } finally {
        if (!awaitingConfirm) {
            pendingCasFile = null;
            pendingCasPwd = '';
            clearCasUploadInputs();
        }
        setButtonBusy(btn, false, '', 'Upload & Reconcile CAS');
    }
}

export function rejectCasMismatch() {
    document.getElementById('casMismatchModal')?.classList.add('hidden');
    pendingCasFile = null;
    pendingCasPwd = '';
    clearCasUploadInputs();
    openCasNoticeModal('Import Cancelled', '<div class="text-slate-300">CAS import cancelled due to identity mismatch. No transactions were added.</div>', false);
}

export async function confirmCasMismatch() {
    document.getElementById('casMismatchModal')?.classList.add('hidden');
    await handleCasUpload(null, true);
}

let cachedCasImports = [];

export async function loadCasImportHistory() {
    const listEl = document.getElementById('casHistoryList');
    if (!listEl || isReadOnlyView()) return;
    const res = await apiFetch('/api/cas/imports');
    if (!res.ok) return;
    cachedCasImports = await res.json();
    const pipeVaultMeta = document.getElementById('pipeVaultMeta');
    const pipeVaultBadge = document.getElementById('pipeVaultBadge');
    if (pipeVaultMeta) {
        pipeVaultMeta.textContent = cachedCasImports.length > 0
            ? `Last: ${formatUtcToLocal(cachedCasImports[0].imported_at)}`
            : 'No statements imported yet';
    }
    if (pipeVaultBadge) {
        pipeVaultBadge.textContent = `${cachedCasImports.length} batch${cachedCasImports.length === 1 ? '' : 'es'}`;
    }
    renderCasImportHistory();
}

function truncateFileName20(rawName) {
    const s = String(rawName || '');
    return s.length > 20 ? `${s.slice(0, 17)}...` : s;
}

export function renderCasImportHistory() {
    const listEl = document.getElementById('casHistoryList');
    if (!listEl) return;
    const onlyChanges = Boolean(document.getElementById('casChangesOnlyToggle')?.checked);
    const items = onlyChanges
        ? cachedCasImports.filter(c => (c.inserted_count || 0) > 0 || (c.active_tx_count || 0) > 0)
        : cachedCasImports;
    if (items.length === 0) {
        const msg = cachedCasImports.length === 0 ? 'No CAS statements imported yet.' : 'No CAS imports resulted in new database transactions.';
        listEl.innerHTML = `<div class="rounded-xl bg-bg border border-border p-4 text-center text-slate-500">${msg}</div>`;
        return;
    }
    listEl.innerHTML = `<div data-pingpong="wiggle" class="w-full max-w-full overflow-x-auto no-scrollbar border border-border rounded-xl">
        <table class="w-full text-left text-xs whitespace-nowrap">
            <thead class="bg-bg text-slate-400 border-b border-border">
                <tr>
                    <th class="px-3.5 py-2.5">Investor</th>
                    <th class="px-3.5 py-2.5">Period Covered</th>
                    <th class="px-3.5 py-2.5">Imported</th>
                    <th class="px-3.5 py-2.5">Statement File</th>
                    <th class="px-3.5 py-2.5">Linked Txns</th>
                    <th class="px-3.5 py-2.5 text-right">Action</th>
                </tr>
            </thead>
            <tbody class="divide-y divide-border/60">${items.map(c => {
                const fullFile = c.file_name || `CAS Import #${c.id}`;
                const shortFile = truncateFileName20(fullFile);
                const subMeta = [c.investor_pan, c.investor_email].filter(Boolean).join(' • ');
                return `<tr>
                <td class="px-3.5 py-2.5"><div class="font-semibold text-slate-100">${escHtml(c.investor_name || 'Unknown Investor')}</div>${subMeta ? `<div class="text-[10px] text-slate-400 font-mono">${escHtml(subMeta)}</div>` : ''}</td>
                <td class="px-3.5 py-2.5 font-mono text-[11px] text-slate-300">${escHtml(c.statement_from)} → ${escHtml(c.statement_to)}</td>
                <td class="px-3.5 py-2.5 text-slate-400">${escHtml(formatUtcToLocal(c.imported_at))}</td>
                <td class="px-3.5 py-2.5 font-mono text-[11px] text-slate-300" title="${escHtml(fullFile)}">${escHtml(shortFile)}</td>
                <td class="px-3.5 py-2.5"><b>${c.active_tx_count}</b> linked <span class="text-slate-500">(${c.skipped_count} dup)</span></td>
                <td class="px-3.5 py-2.5 text-right">
                    <button type="button" onclick="undoSpecificCasImport(${c.id}, '${escHtml(fullFile)}')"
                        class="px-2.5 py-1 rounded-lg bg-red-600/20 hover:bg-red-600/30 text-red-300 border border-red-500/30 text-[11px] font-medium">
                        Undo Import
                    </button>
                </td>
            </tr>`;
            }).join('')}</tbody>
        </table>
    </div>`;
}

export async function undoSpecificCasImport(id, label) {
    if (isReadOnlyView()) return;
    if (!confirm(`Undo '${label}'? All transactions inserted by this CAS import will be permanently removed.`)) return;
    const resBox = document.getElementById('casUploadResult');
    const res = await apiFetch(`/api/cas/imports/${id}`, { method: 'DELETE' });
    const data = await res.json();
    resBox.className = res.ok
        ? 'rounded-xl p-3.5 text-xs border bg-emerald-950/40 border-emerald-700/50 text-emerald-300'
        : 'rounded-xl p-3.5 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
    resBox.textContent = res.ok ? data.message : (data.error || 'Failed undoing CAS import');
    resBox.classList.remove('hidden');
    if (res.ok) { await loadCasImportHistory(); await loadDashboard(); }
}

