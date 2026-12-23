import { apiFetch, escHtml } from './api.js';
import { loadDashboard } from './overview.js';
import { setButtonBusy, showBoxSpinner } from './ui-spinner.js';

export async function exportExcel() {
    const btn = document.getElementById('btnExportXlsx');
    setButtonBusy(btn, true, 'Generating...', '<span>Export .XLSX</span>');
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
        setButtonBusy(btn, false, '', '<span>Export .XLSX</span>');
    }
}

export async function handleCasUpload(e) {
    e.preventDefault();
    const btn = document.getElementById('casUploadBtn');
    const resBox = document.getElementById('casUploadResult');
    const fileInput = document.getElementById('casFileInput');
    if (!fileInput.files.length) return;

    const formData = new FormData();
    formData.append('file', fileInput.files[0]);
    const pwd = document.getElementById('casPdfPass').value.trim();
    if (pwd) formData.append('password', pwd);

    setButtonBusy(btn, true, 'Parsing & Importing CAS...', 'Upload & Reconcile CAS');
    showBoxSpinner(resBox, 'Decrypting PDF, parsing transactions, and reconciling units... Please wait.');

    try {
        const res = await apiFetch('/api/cas/upload', { method: 'POST', body: formData });
        const data = await res.json();
        if (!res.ok) throw new Error(data.error || 'CAS upload failed');

        const warnHtml = (data.reconciliation_warnings || []).length > 0
            ? `<div class="mt-2 pt-2 border-t border-amber-700/40 text-amber-300 space-y-1">
                <div class="font-semibold">Unit Reconciliation Warnings (${data.reconciliation_warnings.length}):</div>
                ${data.reconciliation_warnings.map(w => `<div>• ${escHtml(w.fund_name)} (${escHtml(w.folio_no)}): Calc <b>${w.calculated_units}</b> vs CAS <b>${w.cas_printed_balance}</b></div>`).join('')}
               </div>`
            : '';
        resBox.className = 'rounded-xl p-3.5 text-xs border bg-emerald-950/40 border-emerald-700/50 text-emerald-300';
        resBox.innerHTML = `<div><b>Import Complete:</b> Parsed ${data.total_parsed} rows (${data.inserted_count} new, ${data.skipped_duplicates} duplicates skipped).</div>${warnHtml}`;
        await loadDashboard();
    } catch (err) {
        resBox.className = 'rounded-xl p-3.5 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
        resBox.textContent = err.message;
    } finally {
        setButtonBusy(btn, false, '', 'Upload & Reconcile CAS');
    }
}

