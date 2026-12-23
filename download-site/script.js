import { animate } from 'motion/mini';

const motionAllowed = window.matchMedia('(prefers-reduced-motion: no-preference)');
const previewTabs = [...document.querySelectorAll('[data-preview]')];
const panel = document.querySelector('#preview-panel');
const previewImage = document.querySelector('#preview-image');
const caption = document.querySelector('#preview-caption');
const previews = {
    player: ['rust-player.webp', 'Desktop player with search results, playback controls, and album artwork', 'Search and play without leaving your library.'],
    lyrics: ['rust-lyrics.webp', 'Metrolist showing synced lyrics in the playback view', 'Click a timed lyric to jump to that part of the song.'],
    settings: ['rust-settings.webp', 'Metrolist desktop settings with theme and cache controls', 'Manage wallpaper lyrics, CAVA, and the floating player from Settings.'],
    queue: ['rust-queue.webp', 'The Metrolist play queue in a sidebar beside the cached library', 'Keep the queue beside your library while you browse.'],
};

let activeTab = previewTabs[0];
let imageAnimation;
let selection = 0;

async function selectPreview(tab) {
    if (tab === activeTab) return;
    const request = ++selection;
    activeTab = tab;
    previewTabs.forEach((candidate) => {
        candidate.tabIndex = candidate === tab ? 0 : -1;
        candidate.setAttribute('aria-selected', String(candidate === tab));
    });
    panel.setAttribute('aria-labelledby', tab.id);
    const [file, alt, description] = previews[tab.dataset.preview];
    const next = new Image();
    next.src = 'assets/' + file;
    try {
        await next.decode();
    } catch {
        if (request === selection) caption.textContent = 'Preview unavailable.';
        return;
    }
    if (request !== selection) return;
    imageAnimation?.cancel();
    previewImage.src = next.src;
    previewImage.alt = alt;
    caption.textContent = description;
    if (motionAllowed.matches) {
        imageAnimation = animate(previewImage, { opacity: [0.45, 1] }, { duration: 0.24, ease: 'easeOut' });
    }
}

for (const tab of previewTabs) {
    tab.addEventListener('click', () => selectPreview(tab));
    tab.addEventListener('keydown', (event) => {
        const index = previewTabs.indexOf(tab);
        const last = previewTabs.length - 1;
        let next;
        switch (event.key) {
            case 'ArrowRight': next = (index + 1) % previewTabs.length; break;
            case 'ArrowLeft': next = (index + last) % previewTabs.length; break;
            case 'Home': next = 0; break;
            case 'End': next = last; break;
            default: return;
        }
        event.preventDefault();
        previewTabs[next].focus();
        selectPreview(previewTabs[next]);
    });
}

if (motionAllowed.matches) {
    animate('.hero-intro', { opacity: [0.7, 1], transform: ['translateY(9px)', 'translateY(0px)'] },
        { duration: 0.35, ease: [0.2, 0.7, 0.25, 1] });
}

const repository = 'mumtazka/metrolist';
const releases = 'https://github.com/' + repository + '/releases';
const assetTypes = { windows: /\.exe$/i, linux: /\.deb$/i };

async function loadDownloads() {
    try {
        const response = await fetch('https://api.github.com/repos/' + repository + '/releases/latest',
            { signal: AbortSignal.timeout(5000) });
        if (!response.ok) return;
        const release = await response.json();
        if (!Array.isArray(release.assets)) return;

        let matched = 0;
        for (const row of document.querySelectorAll('[data-platform]')) {
            const type = row.dataset.platform;
            const asset = release.assets.find(({ name, browser_download_url: url }) =>
                typeof name === 'string' && assetTypes[type].test(name) &&
                typeof url === 'string' && url.startsWith(releases + '/download/'));
            if (!asset) continue;
            const link = row.querySelector('.installer');
            link.href = asset.browser_download_url;
            link.dataset.asset = '';
            link.setAttribute('aria-label', 'Download Metrolist for ' + row.querySelector('h3').textContent);
            row.querySelector('.action').textContent = 'Download';
            row.querySelector('.arrow').textContent = '↓';
            if (Number.isFinite(asset.size) && asset.size > 0) {
                row.querySelector('.asset-meta').append(' · ' + (asset.size / 1048576).toFixed(1) + ' MB');
            }
            matched++;
        }
        if (matched && typeof release.tag_name === 'string') {
            document.querySelector('#release-note').textContent = 'Latest GitHub release · ' + release.tag_name;
        }
    } catch {
        // The static GitHub Releases links remain usable if the API is unavailable.
    }
}

loadDownloads();
