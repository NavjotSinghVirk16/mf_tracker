let isChartMaximized = false;
let listenersBound = false;

function isMobileViewport() {
    return window.matchMedia('(max-width: 768px)').matches || ('ontouchstart' in window && window.innerWidth <= 1024);
}

function updateMaximizeUi(active, onResize) {
    const container = document.getElementById('chartCardContainer');
    const iconMax = document.getElementById('iconChartMax');
    const iconMin = document.getElementById('iconChartMin');
    const label = document.getElementById('labelChartMax');
    const subtitle = document.getElementById('chartSubtitle');
    if (!container) return;

    isChartMaximized = active;
    const mobileFs = active && isMobileViewport();
    container.classList.toggle('chart-maximized', active);
    container.classList.toggle('force-landscape', mobileFs);
    document.body.style.overflow = active ? 'hidden' : '';
    if (mobileFs) window.scrollTo(0, 1);
    container.style.width = '';
    container.style.height = '';

    if (iconMax) iconMax.classList.toggle('hidden', active);
    if (iconMin) iconMin.classList.toggle('hidden', !active);
    if (label) label.textContent = active ? 'Exit Fullscreen' : 'Maximize';
    if (subtitle) subtitle.classList.toggle('hidden', mobileFs);

    if (onResize) {
        setTimeout(onResize, 60);
        setTimeout(onResize, 280);
    }
}

export async function toggleChartMaximize(onResize) {
    const container = document.getElementById('chartCardContainer');
    if (!container) return;

    if (!isChartMaximized) {
        updateMaximizeUi(true, onResize);
        try {
            if (container.requestFullscreen && !document.fullscreenElement) await container.requestFullscreen();
            else if (container.webkitRequestFullscreen && !document.webkitFullscreenElement) await container.webkitRequestFullscreen();
        } catch { }

        if (isMobileViewport() && screen.orientation?.lock) {
            try {
                await screen.orientation.lock('landscape');
                container.classList.remove('force-landscape');
                if (onResize) setTimeout(onResize, 120);
            } catch { }
        }
    } else {
        try { screen.orientation?.unlock?.(); } catch { }
        try {
            if (document.fullscreenElement) await document.exitFullscreen();
            else if (document.webkitFullscreenElement) await document.webkitExitFullscreen();
        } catch { }
        updateMaximizeUi(false, onResize);
    }
}

export function bindFullscreenListeners(onResize) {
    if (listenersBound) return;
    listenersBound = true;
    window.addEventListener('resize', () => onResize?.());
    window.addEventListener('orientationchange', () => setTimeout(() => onResize?.(), 150));
    document.addEventListener('keydown', (e) => { if (e.key === 'Escape' && isChartMaximized) toggleChartMaximize(onResize); });
    const onFsChange = () => {
        if (!(document.fullscreenElement || document.webkitFullscreenElement) && isChartMaximized) updateMaximizeUi(false, onResize);
        else setTimeout(() => onResize?.(), 80);
    };
    document.addEventListener('fullscreenchange', onFsChange);
    document.addEventListener('webkitfullscreenchange', onFsChange);
}
