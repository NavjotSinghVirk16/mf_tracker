import { escHtml } from './api.js';

export function showAppToast(message, tone = 'info') {
    if (!message) return;
    let host = document.getElementById('mfToastHost');
    if (!host) {
        host = document.createElement('div');
        host.id = 'mfToastHost';
        host.className = 'fixed bottom-16 md:bottom-5 right-3 sm:right-5 z-40 flex flex-col gap-2 max-w-xs sm:max-w-sm pointer-events-none';
        document.body.appendChild(host);
    }
    while (host.children.length >= 2) host.firstElementChild?.remove();

    const dot = tone === 'success' ? 'bg-emerald-400' : (tone === 'warn' ? 'bg-amber-400' : 'bg-blue-400');
    const el = document.createElement('div');
    el.className = 'pointer-events-auto flex items-center gap-2.5 px-3.5 py-2.5 rounded-xl bg-card/95 backdrop-blur-md border border-border/90 shadow-xl text-xs text-slate-200 transition-all duration-300 opacity-0 translate-y-2';
    el.innerHTML = `<span class="w-2 h-2 rounded-full ${dot} shrink-0"></span><span class="leading-snug flex-1">${escHtml(message)}</span>`;
    host.appendChild(el);

    requestAnimationFrame(() => el.classList.remove('opacity-0', 'translate-y-2'));
    setTimeout(() => {
        el.classList.add('opacity-0', 'translate-y-2');
        setTimeout(() => el.remove(), 300);
    }, 4000);
}
