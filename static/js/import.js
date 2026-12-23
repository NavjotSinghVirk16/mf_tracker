import { apiFetch } from './api.js';
import { loadDashboard } from './overview.js';

export async function exportExcel() {
    const btn = document.getElementById('btnExportXlsx');
    btn.textContent = 'Generating...';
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
        btn.innerHTML = '<span>Export .XLSX</span>';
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

    btn.disabled = true;
    btn.textContent = 'Parsing & Importing...';
    resBox.classList.add('hidden');

    try {
        const res = await apiFetch('/api/cas/upload', { method: 'POST', body: formData });
        const data = await res.json();
        if (!res.ok) throw new Error(data.error || 'CAS upload failed');

        resBox.className = 'rounded-xl p-3.5 text-xs border bg-emerald-950/40 border-emerald-700/50 text-emerald-300';
        resBox.innerHTML = `<b>Import Complete:</b> Parsed ${data.total_parsed} rows (${data.inserted_count} new, ${data.skipped_duplicates} duplicates skipped).`;
        resBox.classList.remove('hidden');
        await loadDashboard();
    } catch (err) {
        resBox.className = 'rounded-xl p-3.5 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
        resBox.textContent = err.message;
        resBox.classList.remove('hidden');
    } finally {
        btn.disabled = false;
        btn.textContent = 'Upload & Reconcile CAS';
    }
}

