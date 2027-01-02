import { apiFetch, state, mfLog, isReadOnlyView, syncDatePickerBounds, loadUiConfig } from './core/index.js';
import { setAuthMode, handleAuth, logout, enterApp, togglePassVisibility, updatePasswordStrength, renderContextualPwMeter, submitForcedPasswordChange } from './auth/index.js';

import { loadDashboard, setHoldingsFilter, renderHoldings, onHoldingFilterSelectChange, onHoldingSortMetricChange, toggleHoldingSortDir, openFundDrawerByKey } from './overview/index.js';
import { closeFundDrawer, setDrawerTxFilter } from './overview/index.js';
import { cycleKpiDelta } from './overview/index.js';
import { loadChartData, setChartViewMode, zoomOutCyclone, setChartPeriod, setChartInterval, setChartLeftMetric, setChartRightMetric, toggleChartOverlay, setChartHurdleRate, setChartStatus, onChartFilterChange, toggleChartFund, clearSelectedChartFunds, toggleChartCategory, clearSelectedChartCategories, resizeChart, disposeChart, toggleChartMaximize, resetChartFilters, toggleChartSeries, openChartForIsin } from './chart/index.js';
import { toggleTxBubbleMode } from './chart/index.js';
import { toggleMultiSelectMenu } from './chart/index.js';
import { toggleMobileActionMenu, closeMobileActionMenu } from './core/index.js';
import { loadCapitalGains, switchTaxPane, toggleIncludeLossFolio, onTaxBufferChange } from './tax/index.js';
import { setTaxLotTermFilter, renderTaxLots, toggleTaxLotGroup, toggleAllTaxGroups, onTaxLotSortMetricChange, toggleTaxLotSortDir } from './tax/index.js';
import { loadTransactionsExplorer, renderTransactionsExplorer, setTxPeriod, setTxTypeFilter, toggleTxFundGroup, toggleAllTxFundGroups, onTxSortMetricChange, toggleTxSortDir } from './ledger/index.js';
import { openTxModal, closeTxModal, submitTxModal, deleteTxEntry, syncTxGrossFromUnitsNav, applyTxFundPreset, checkPendingTxReviews, openHitlReviewModal, closeHitlReviewModal, submitHitlResolution, switchTxPane, refreshHitlHub, submitIsinLinkResolution, toggleSelectAllIsinCodes, moveIsinCandidateRow, setUnsubscribedIsinDrawerOpen, approveAllHighConfidenceIsinHints, generateGeminiIsinHints, copyGeminiPromptForIsins, promptPasteGeminiHints, setHitlCategoryFilter, setHitlConfidenceFilter, viewTxReviewSnapshot, closePdfSnapshotModal, resolveUnifiedCasReview } from './ledger/index.js';
import { exportExcel, handleCasUpload, handleCasDragOver, handleCasDragLeave, handleCasFileDrop, rejectCasMismatch, confirmCasMismatch, closeCasNoticeModal, loadCasImportHistory, renderCasImportHistory, undoSpecificCasImport } from './import/index.js';
import { loadCamsAutoSettings, handleSaveCamsAuto, autoSaveCamsSection1, triggerCamsInboxSyncNow, triggerCamsCasRequest, validateCamsReqDates, syncMaxEmailsHint, toggleCamsAutomationDrawer, syncCamsAutoBadge, onAutoGenToggleChange, applyImapProviderPreset, onImapEmailChange } from './import/index.js';
import { applyRolePermissions, loadAccountProfile, loadAboutInfo, loadCasIdentityRules, updateCasIdentityRulePolicy, deleteCasIdentityRule, handleSaveProfile, onUseLocalTimezoneToggle, onPreferredTimezoneSelectChange, handleSaveAiAssistant, clearUserGeminiKey, toggleUserLiveUpdates, handleChangePassword, openDeleteSelfModal, closeDeleteSelfModal, submitDeleteSelfAccount, refreshVaultSwitcher, handleGrantShare, updateShareScope, revokeShareUser, switchViewingVault, onShareSearchInput, pickShareCandidate, handleSendViewRequest, openApproveShareModal, closeApproveShareModal, submitApproveShareRequest, declineOrCancelRequest, maybeOpenOnboardingDeck, dismissOnboardingDeck, setOnboardingStep, stepOnboardingDeck, finishOnboardingDeck } from './auth/index.js';
import { loadAdminUsers, toggleUserRole, toggleDailyCasPrivilege, openResetModal, closeResetModal, submitAdminPasswordReset, deleteUserAccount, loadSyncHealth, triggerManualBackfill, runMaintenanceFix, applySqlPreset, executeAdminSql, loadRuntimeLogLevel, applyBackendLogLevel, setFrontendLogLevel, loadAdminConfigs, saveModuleConfig, resetModuleConfigDefaults, onConfigFieldPreview, setConfigViewMode, hasUnsavedConfigs } from './admin/index.js';
import { initPingPongScroller, showPartialInfoPopover, hidePartialInfoPopover } from './core/index.js';

const loadedPartials = new Set();

export function resetAppUiOnLogout() {
    document.body?.classList.remove('ro-vault-theme');
    disposeChart();
    loadedPartials.clear();
    ['chart', 'tax', 'transactions', 'import', 'settings'].forEach(t => {
        const el = document.getElementById(`section-${t}`);
        if (el) el.innerHTML = '';
    });
    const holdEl = document.getElementById('holdingsContainer');
    if (holdEl) holdEl.innerHTML = '';
}

async function ensurePartialLoaded(tab) {
    if (loadedPartials.has(tab)) return;
    const container = document.getElementById(`section-${tab}`);
    if (!container || container.innerHTML.trim() !== '') {
        loadedPartials.add(tab);
        return;
    }
    mfLog.debug('UI', `Fetching lazy HTML partial: /partials/${tab}.html`);
    const res = await fetch(`/partials/${tab}.html`);
    if (res.ok) {
        container.innerHTML = await res.text();
        loadedPartials.add(tab);
        syncDatePickerBounds(container);
        if (tab === 'settings') applyRolePermissions();
    } else {
        mfLog.error('UI', `Failed loading partial /partials/${tab}.html (${res.status})`);
    }
}

export async function switchTab(tab) {
    if (tab === 'import' && isReadOnlyView()) tab = 'overview';
    const curTab = document.querySelector('.nav-btn.bg-card')?.dataset.tab;
    if (curTab === 'settings' && tab !== 'settings' && hasUnsavedConfigs() && !confirm('You have unsaved configuration changes. Leave without saving?')) return;
    mfLog.debug('UI', `Switching active tab -> ${tab}`);
    await ensurePartialLoaded(tab);
    ['overview', 'chart', 'tax', 'transactions', 'import', 'settings'].forEach(t => {
        document.getElementById(`section-${t}`).classList.toggle('hidden', t !== tab);
    });
    document.querySelectorAll('.nav-btn').forEach(b => {
        const keepHidden = b.classList.contains('hidden') ? ' hidden' : '';
        b.className = (b.dataset.tab === tab
            ? 'nav-btn px-3 py-1.5 rounded-lg text-xs font-medium bg-card text-blue-400'
            : 'nav-btn px-3 py-1.5 rounded-lg text-xs font-medium text-slate-400 hover:text-white') + keepHidden;
    });
    closeMobileActionMenu();
    document.querySelectorAll('.mnav-btn').forEach(b => {
        const keepHidden = b.classList.contains('hidden') ? ' hidden' : '';
        b.className = (b.dataset.tab === tab
            ? 'mnav-btn flex-1 flex flex-col items-center justify-center py-1 rounded-xl text-[10px] font-semibold text-blue-400 bg-bg/70 transition'
            : 'mnav-btn flex-1 flex flex-col items-center justify-center py-1 rounded-xl text-[10px] font-medium text-slate-400 transition') + keepHidden;
    });
    if (tab === 'import') {
        await refreshVaultSwitcher();
        await loadCasImportHistory();
        await loadCamsAutoSettings();
    } else if (tab === 'chart') {
        await loadChartData();
        setTimeout(resizeChart, 80);
    } else if (tab === 'tax') {
        await loadCapitalGains();
    } else if (tab === 'transactions') {
        await refreshVaultSwitcher();
        await loadTransactionsExplorer();
        await refreshHitlHub();
    } else if (tab === 'settings') {
        await switchSettingsSubtab('profile');
    }
}
export async function switchSettingsSubtab(sub) {
    const curSub = document.querySelector('.subtab-btn.bg-blue-600')?.dataset.subtab;
    if (curSub === 'configs' && sub !== 'configs' && hasUnsavedConfigs() && !confirm('You have unsaved configuration changes. Switch subtab without saving?')) return;
    ['profile', 'users', 'configs', 'maintenance', 'about'].forEach(s => {
        document.getElementById(`subtab-${s}`)?.classList.toggle('hidden', s !== sub);
    });
    document.querySelectorAll('.subtab-btn').forEach(b => {
        if (b.classList.contains('hidden')) return;
        b.className = b.dataset.subtab === sub
            ? 'subtab-btn px-3.5 py-2 rounded-xl text-xs font-semibold bg-blue-600 text-white'
            : 'subtab-btn px-3.5 py-2 rounded-xl text-xs font-semibold text-slate-400 hover:text-white';
    });
    if (sub === 'profile') { await loadAccountProfile(); await refreshVaultSwitcher(); }
    else if (sub === 'users') await loadAdminUsers();
    else if (sub === 'configs') await loadAdminConfigs();
    else if (sub === 'maintenance') await loadSyncHealth();
    else if (sub === 'about') await loadAboutInfo();
}

export async function openUserProfileSettings() {
    await switchTab('settings');
}

Object.assign(window, {
    mfLog, resetAppUiOnLogout, closeFundDrawer, openFundDrawerByKey, openChartForIsin, setDrawerTxFilter, showPartialInfoPopover, hidePartialInfoPopover,
    setAuthMode, handleAuth, logout, togglePassVisibility, updatePasswordStrength, renderContextualPwMeter, submitForcedPasswordChange,
    switchTab, switchSettingsSubtab, openUserProfileSettings, loadDashboard, setHoldingsFilter, renderHoldings, onHoldingFilterSelectChange, onHoldingSortMetricChange, toggleHoldingSortDir, cycleKpiDelta,
    loadChartData, setChartViewMode, zoomOutCyclone, setChartPeriod, setChartInterval, setChartLeftMetric, setChartRightMetric, toggleChartOverlay, setChartHurdleRate, setChartStatus, onChartFilterChange, toggleChartFund, clearSelectedChartFunds, toggleChartCategory, clearSelectedChartCategories, toggleMultiSelectMenu, toggleChartMaximize, resetChartFilters, toggleChartSeries, toggleMobileActionMenu, closeMobileActionMenu,
    toggleTxBubbleMode,
    loadCapitalGains, switchTaxPane, toggleIncludeLossFolio, onTaxBufferChange, setTaxLotTermFilter, renderTaxLots, toggleTaxLotGroup, toggleAllTaxGroups, onTaxLotSortMetricChange, toggleTaxLotSortDir,
    loadTransactionsExplorer, renderTransactionsExplorer, setTxPeriod, setTxTypeFilter, toggleTxFundGroup, toggleAllTxFundGroups, onTxSortMetricChange, toggleTxSortDir,
    openTxModal, closeTxModal, submitTxModal, deleteTxEntry, syncTxGrossFromUnitsNav, applyTxFundPreset, checkPendingTxReviews, openHitlReviewModal, closeHitlReviewModal, submitHitlResolution, switchTxPane, refreshHitlHub, submitIsinLinkResolution, toggleSelectAllIsinCodes, moveIsinCandidateRow, setUnsubscribedIsinDrawerOpen, approveAllHighConfidenceIsinHints, generateGeminiIsinHints, copyGeminiPromptForIsins, promptPasteGeminiHints, setHitlCategoryFilter, setHitlConfidenceFilter, viewTxReviewSnapshot, closePdfSnapshotModal, resolveUnifiedCasReview, exportExcel, handleCasUpload, handleCasDragOver, handleCasDragLeave, handleCasFileDrop, rejectCasMismatch, confirmCasMismatch, closeCasNoticeModal, loadCasImportHistory, renderCasImportHistory, undoSpecificCasImport,
    handleSaveCamsAuto, autoSaveCamsSection1, triggerCamsInboxSyncNow, triggerCamsCasRequest, validateCamsReqDates, syncMaxEmailsHint, toggleCamsAutomationDrawer, syncCamsAutoBadge, onAutoGenToggleChange, applyImapProviderPreset, onImapEmailChange,
    loadCasIdentityRules, updateCasIdentityRulePolicy, deleteCasIdentityRule, handleSaveProfile, onUseLocalTimezoneToggle, onPreferredTimezoneSelectChange, handleSaveAiAssistant, clearUserGeminiKey, toggleUserLiveUpdates, handleChangePassword, openDeleteSelfModal, closeDeleteSelfModal, submitDeleteSelfAccount, handleGrantShare, updateShareScope, revokeShareUser, switchViewingVault, onShareSearchInput, pickShareCandidate, handleSendViewRequest, openApproveShareModal, closeApproveShareModal, submitApproveShareRequest, declineOrCancelRequest, maybeOpenOnboardingDeck, dismissOnboardingDeck, setOnboardingStep, stepOnboardingDeck, finishOnboardingDeck,
    loadAdminUsers, toggleUserRole, toggleDailyCasPrivilege, openResetModal, closeResetModal, submitAdminPasswordReset, deleteUserAccount,
    loadSyncHealth, triggerManualBackfill, runMaintenanceFix, applySqlPreset, executeAdminSql, loadRuntimeLogLevel, applyBackendLogLevel, setFrontendLogLevel, loadAdminConfigs, saveModuleConfig, resetModuleConfigDefaults, onConfigFieldPreview, setConfigViewMode,
});

async function waitForBackendReady() {
    const overlay = document.getElementById('startupHoldingOverlay');
    while (true) {
        try {
            const res = await fetch('/api/health');
            const data = await res.json().catch(() => ({}));
            if (res.ok && data.ready) {
                overlay?.classList.add('hidden');
                return;
            }
            if (overlay) {
                overlay.classList.remove('hidden');
                const msgEl = document.getElementById('startupHoldingMsg');
                if (msgEl && data.status) msgEl.textContent = data.status;
            }
        } catch {
            overlay?.classList.remove('hidden');
        }
        await new Promise(r => setTimeout(r, 1000));
    }
}

(async function init() {
    if ('serviceWorker' in navigator) navigator.serviceWorker.register('/sw.js').catch(() => {});
    initPingPongScroller();
    await waitForBackendReady();
    await loadUiConfig();
    await ensurePartialLoaded('overview');
    fetch('/api/auth/registration-status').then(r => r.ok ? r.json() : null).then(d => {
        if (d && d.allowed === false) {
            document.getElementById('tabRegisterMode')?.classList.add('hidden');
            document.getElementById('tabLoginMode')?.parentElement?.classList.replace('grid-cols-2', 'grid-cols-1');
        }
    }).catch(() => {});
    const authNotice = sessionStorage.getItem('mf_auth_notice');
    if (authNotice) {
        sessionStorage.removeItem('mf_auth_notice');
        const errBox = document.getElementById('authError');
        if (errBox) {
            errBox.className = 'text-xs text-emerald-300 bg-emerald-950/40 border border-emerald-700/50 rounded-lg p-2.5';
            errBox.textContent = authNotice;
            errBox.classList.remove('hidden');
        }
    }
    if (!state.token) return;
    try {
        const res = await apiFetch('/api/auth/me');
        if (res.ok) await enterApp();
        else await logout();
    } catch {
        await logout();
    }
})();
