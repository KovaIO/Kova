<script lang="ts">
    import { onDestroy, onMount } from "svelte";
    import { invoke } from "@tauri-apps/api/core";
    import { getCurrentWindow } from "@tauri-apps/api/window";
    import { listen, type UnlistenFn } from "@tauri-apps/api/event";
    import { Search, Folder, File as FileIcon, X } from "@lucide/svelte";
    import { fade } from "svelte/transition";
    import WindowAnimation from "$components/WindowAnimation.svelte";
    import { preferences } from "$stores/preferences";

    interface LauncherEntry {
        name: string;
        path: string;
        kind: "app" | "dir" | "file";
        icon?: string | null;
    }

    interface SearchEntry extends LauncherEntry {
        // lowercase name + newline + path, built once at load — the newline
        // keeps cross-boundary matches impossible (input can't contain one)
        search: string;
        snippet?: string;
    }

    interface ContentHit {
        name: string;
        path: string;
        snippet: string;
    }

    // Render cap: DOM nodes per keystroke, not the scan, cause the freeze.
    const MAX_RESULTS = 100;

    const FILE_TYPES: Record<string, [string, string]> = {
        pdf: ["PDF", "#e05252"],
        doc: ["DOC", "#5b8def"],
        docx: ["DOCX", "#5b8def"],
        rtf: ["RTF", "#5b8def"],
        odt: ["ODT", "#5b8def"],
        xls: ["XLS", "#3fbf7f"],
        xlsx: ["XLSX", "#3fbf7f"],
        csv: ["CSV", "#3fbf7f"],
        ppt: ["PPT", "#ef8f3c"],
        pptx: ["PPTX", "#ef8f3c"],
        zip: ["ZIP", "#a78bfa"],
        rar: ["RAR", "#a78bfa"],
        "7z": ["7Z", "#a78bfa"],
        tar: ["TAR", "#a78bfa"],
        gz: ["GZ", "#a78bfa"],
        png: ["PNG", "#2fbfb0"],
        jpg: ["JPG", "#2fbfb0"],
        jpeg: ["JPEG", "#2fbfb0"],
        gif: ["GIF", "#2fbfb0"],
        webp: ["WEBP", "#2fbfb0"],
        svg: ["SVG", "#2fbfb0"],
        bmp: ["BMP", "#2fbfb0"],
        mp3: ["MP3", "#d667c9"],
        wav: ["WAV", "#d667c9"],
        flac: ["FLAC", "#d667c9"],
        ogg: ["OGG", "#d667c9"],
        m4a: ["M4A", "#d667c9"],
        mp4: ["MP4", "#5ec8f0"],
        mkv: ["MKV", "#5ec8f0"],
        avi: ["AVI", "#5ec8f0"],
        mov: ["MOV", "#5ec8f0"],
        webm: ["WEBM", "#5ec8f0"],
    };

    function fileType(name: string): [string, string] | null {
        const dot = name.lastIndexOf(".");
        if (dot <= 0) return null;
        return FILE_TYPES[name.slice(dot + 1).toLowerCase()] ?? null;
    }

    // Splits a snippet around case-insensitive matches of the query so the
    // card can mark them; plain interpolation, never raw HTML from files.
    function snippetParts(
        text: string,
        q: string,
    ): { text: string; match: boolean }[] {
        if (!q) return [{ text, match: false }];
        const lower = text.toLowerCase();
        const needle = q.toLowerCase();
        const parts: { text: string; match: boolean }[] = [];
        let i = 0;
        for (;;) {
            const idx = lower.indexOf(needle, i);
            if (idx === -1) break;
            if (idx > i) parts.push({ text: text.slice(i, idx), match: false });
            parts.push({ text: text.slice(idx, idx + needle.length), match: true });
            i = idx + needle.length;
        }
        if (i < text.length) parts.push({ text: text.slice(i), match: false });
        return parts;
    }

    let query = $state("");
    let entries = $state<SearchEntry[] | null>(null);
    let selected = $state(0);
    let calc = $state<string | null>(null);
    let input = $state<HTMLInputElement | undefined>();
    let listEl = $state<HTMLDivElement | undefined>();
    let searchCardEl = $state<HTMLDivElement | undefined>();
    let menu = $state<{ x: number; y: number; entry: SearchEntry; sel: number } | null>(null);

    let entriesRequested = false;
    let calcSeq = 0;
    let contentSeq = 0;
    let prevTop: number | null = null;
    let searchAnim: Animation | null = null;
    let unlistenOpen: UnlistenFn | undefined;
    let unlistenFocus: UnlistenFn | undefined;

    let needle = $derived(query.trim().toLowerCase());

    let contentHits = $state<ContentHit[]>([]);
    let contentPending = $state(false);

    let results = $derived.by(() => {
        if (!needle || !entries) return [];
        const matches: SearchEntry[] = [];
        for (const e of entries) {
            if (e.search.includes(needle)) {
                matches.push(e);
                if (matches.length >= MAX_RESULTS) break;
            }
        }
        return matches;
    });

    // content hits the name search doesn't already show, as result rows
    let contentOnly = $derived.by(() => {
        const named = new Set(results.map((r) => r.path));
        return contentHits
            .filter((h) => !named.has(h.path))
            .map((h) => ({
                name: h.name,
                path: h.path,
                kind: "file" as const,
                icon: null,
                search: "",
                snippet: h.snippet,
            }));
    });

    let all = $derived([...results, ...contentOnly]);

    async function hideWindow() {
        await getCurrentWindow().hide();
    }

    // One scan per session (app icons + file walk), retried if it failed.
    async function loadEntries() {
        if (entriesRequested) return;
        entriesRequested = true;
        const list = await invoke<LauncherEntry[]>("get_launcher_entries").catch(() => null);
        if (list) {
            entries = list.map((e) => ({ ...e, search: `${e.name}\n${e.path}`.toLowerCase() }));
        } else {
            entriesRequested = false;
        }
    }

    $effect(() => {
        const q = query.trim();
        selected = 0;

        // Only arithmetic-looking input is worth an IPC round-trip.
        const seq = ++calcSeq;
        if (!q || !/[+\-*/^]/.test(q) || !/\d/.test(q)) {
            calc = null;
            return;
        }
        void invoke<string | null>("evaluate_expression", { expr: q }).then((result) => {
            if (seq === calcSeq) calc = result;
        });
    });

    // Content search: 3+ chars is the trigram minimum in SQLite; seq-guarded
    // like calc so stale responses never land. Off setting → no query at all.
    $effect(() => {
        const q = needle;
        const enabled = $preferences?.general.content_search ?? true;
        const seq = ++contentSeq;
        if (q.length < 3 || !enabled) {
            contentHits = [];
            contentPending = false;
            return;
        }
        contentPending = true;
        invoke<ContentHit[]>("search_content", { query: q })
            .then((hits) => {
                if (seq !== contentSeq) return;
                contentHits = hits;
                contentPending = false;
            })
            .catch(() => {
                if (seq === contentSeq) {
                    contentHits = [];
                    contentPending = false;
                }
            });
    });

    // FLIP: remember where the search card sat before a layout change…
    $effect.pre(() => {
        void needle;
        void entries;
        void results;
        void contentOnly;
        void calc;
        prevTop = searchCardEl?.getBoundingClientRect().top ?? null;
    });

    // …then slide it from there to where it landed.
    $effect(() => {
        void needle;
        void entries;
        void results;
        void contentOnly;
        void calc;
        flipSearchCard();
    });

    function flipSearchCard() {
        const el = searchCardEl;
        if (!el || prevTop === null) return;
        const delta = prevTop - el.getBoundingClientRect().top;
        if (Math.abs(delta) < 1) return;
        searchAnim?.cancel();
        searchAnim = el.animate(
            [{ transform: `translateY(${delta}px)` }, { transform: "translateY(0)" }],
            { duration: 200, easing: "cubic-bezier(0.22, 1, 0.36, 1)" },
        );
    }

    function clearSearch() {
        query = "";
        input?.focus();
    }

    function scrollSelectedIntoView() {
        if (!listEl) return;
        const el = listEl.querySelector(`[data-i="${selected}"]`);
        el?.scrollIntoView({ block: "nearest" });
    }

    function onKeydown(event: KeyboardEvent) {
        if (menu) {
            if (event.key === "ArrowDown" || event.key === "ArrowUp") {
                event.preventDefault();
                menu = {
                    ...menu,
                    sel:
                        event.key === "ArrowDown"
                            ? Math.min(menu.sel + 1, 1)
                            : Math.max(menu.sel - 1, 0),
                };
                return;
            }
            if (event.key === "Enter") {
                event.preventDefault();
                const m = menu;
                closeMenu();
                if (m.sel === 0) void launch(m.entry);
                else void reveal(m.entry.path);
                return;
            }
            if (event.key !== "Escape") closeMenu();
        }
        if (event.key === "ArrowDown") {
            event.preventDefault();
            if (all.length) {
                selected = Math.min(selected + 1, all.length - 1);
                scrollSelectedIntoView();
            }
        } else if (event.key === "ArrowUp") {
            event.preventDefault();
            selected = Math.max(selected - 1, 0);
            scrollSelectedIntoView();
        } else if (event.key === "Enter") {
            const entry = all[selected];
            if (entry && event.shiftKey) {
                // keyboard equivalent of right-clicking the selected card
                openMenuForKeyboard(entry, selected);
            } else if (entry) {
                void launch(entry);
            }
        } else if (event.key === "Escape") {
            event.preventDefault();
            if (menu) closeMenu();
            else if (query) query = "";
            else void hideWindow();
        } else if (
            event.key.length === 1 &&
            !event.ctrlKey &&
            !event.metaKey &&
            !event.altKey &&
            document.activeElement !== input
        ) {
            // focus during keydown routes the typed character into the search box
            input?.focus();
        }
    }

    async function launch(entry: LauncherEntry) {
        try {
            await invoke("launch_app", { path: entry.path });
            query = "";
            calc = null;
        } catch (err) {
            console.error("launch failed", err);
        }
    }

    function openMenu(event: MouseEvent, entry: SearchEntry, index: number) {
        event.preventDefault(); // suppresses the native context menu
        selected = index;
        showMenu(event.clientX, event.clientY, entry);
    }

    function openMenuForKeyboard(entry: SearchEntry, index: number) {
        selected = index;
        const rect = listEl?.querySelector(`[data-i="${index}"]`)?.getBoundingClientRect();
        if (!rect) return;
        showMenu(rect.right - 180, rect.bottom, entry);
    }

    function showMenu(x: number, y: number, entry: SearchEntry) {
        // clamped so the menu never hangs off the window
        menu = {
            x: Math.min(x, window.innerWidth - 180),
            y: Math.min(y, window.innerHeight - 95),
            entry,
            sel: 0,
        };
    }

    function closeMenu() {
        menu = null;
    }

    async function reveal(path: string) {
        try {
            await invoke("reveal_path", { path });
            // the folder is the point of revealing: get out of its way
            await hideWindow();
        } catch (err) {
            console.error("reveal failed", err);
        }
    }

    function resetPanel() {
        query = "";
        calc = null;
        menu = null;
    }

    onMount(() => {
        void loadEntries();

        (async () => {
            unlistenOpen = await listen("window-opened", () => {
                resetPanel();
                input?.focus();
            });

            const win = getCurrentWindow();
            unlistenFocus = await win.onFocusChanged(({ payload: focused }) => {
                if (focused) input?.focus();
                else resetPanel();
            });
        })();

        input?.focus();
        window.addEventListener("keydown", onKeydown);
        window.addEventListener("click", closeMenu);
    });

    onDestroy(() => {
        unlistenOpen?.();
        unlistenFocus?.();
        window.removeEventListener("keydown", onKeydown);
        window.removeEventListener("click", closeMenu);
    });
</script>

<WindowAnimation>
    <div
        class="page"
        role="presentation"
        onclick={(e) => {
            if (e.target === e.currentTarget) hideWindow();
        }}
    >
        <div class="panel">
            <div class="search-card" bind:this={searchCardEl}>
                <Search class="search-icon" size={14} />
                <input
                    bind:this={input}
                    class="search-input"
                    type="search"
                    placeholder="Search apps, files, math"
                    bind:value={query}
                />
                {#if query}
                    <button
                        class="clear-btn"
                        type="button"
                        aria-label="Clear search"
                        onclick={clearSearch}
                    >
                        <X size={13} strokeWidth={2.5} />
                    </button>
                {/if}
            </div>

            {#if needle}
                <div class="list-card" bind:this={listEl} in:fade={{ duration: 140 }}>
                    {#if entries === null}
                        <p class="empty" in:fade={{ duration: 120 }}>Loading…</p>
                    {:else if calc || all.length > 0 || contentPending}
                        <div class="list">
                            {#if calc}
                                <div class="calc-card" in:fade={{ duration: 120 }}>
                                    <span class="calc-expr">{query.trim()}</span>
                                    <span class="calc-value">= {calc}</span>
                                </div>
                            {/if}

                            {#each all as entry, i}
                                <button
                                    class="entry-card"
                                    class:selected={i === selected}
                                    data-i={i}
                                    type="button"
                                    in:fade={{ duration: 120 }}
                                    onclick={() => launch(entry)}
                                    oncontextmenu={(e) => openMenu(e, entry, i)}
                                    onmouseenter={() => (selected = i)}
                                >
                                    {#if entry.kind === "app"}
                                        {#if entry.icon}
                                            <img
                                                class="entry-icon"
                                                src={`data:image/png;base64,${entry.icon}`}
                                                alt=""
                                            />
                                        {:else}
                                            <span class="entry-icon placeholder"></span>
                                        {/if}
                                    {:else if entry.kind === "dir"}
                                        <span class="entry-icon kind"><Folder size={15} /></span>
                                    {:else}
                                        {@const ft = fileType(entry.name)}
                                        {#if ft}
                                            <span
                                                class="entry-icon kind file-type"
                                                style="color: {ft[1]}; background: color-mix(in srgb, {ft[1]} 14%, var(--color-button-bg))"
                                            >
                                                {ft[0]}
                                            </span>
                                        {:else}
                                            <span class="entry-icon kind"><FileIcon size={15} /></span>
                                        {/if}
                                    {/if}
                                    <span class="entry-info">
                                        <span class="entry-name">{entry.name}</span>
                                        <span class="entry-path">{entry.path}</span>
                                        {#if entry.snippet}
                                            <span class="entry-snippet">{#each snippetParts(entry.snippet, needle) as part}{#if part.match}<mark>{part.text}</mark>{:else}{part.text}{/if}{/each}</span>
                                        {/if}
                                    </span>
                                </button>
                            {/each}
                        </div>
                    {:else if !calc && all.length === 0 && !contentPending}
                        <p class="empty" in:fade={{ duration: 120 }}>
                            No results for "{query.trim()}"
                        </p>
                    {/if}
                </div>
            {/if}
        </div>

        {#if menu}
            {@const m = menu}
            <div class="ctx-menu" style="left: {m.x}px; top: {m.y}px" role="menu">
                <button
                    class="ctx-item"
                    class:selected={m.sel === 0}
                    type="button"
                    role="menuitem"
                    onmouseenter={() => (menu = { ...m, sel: 0 })}
                    onclick={() => void launch(m.entry)}
                >
                    Open
                </button>
                <button
                    class="ctx-item"
                    class:selected={m.sel === 1}
                    type="button"
                    role="menuitem"
                    onmouseenter={() => (menu = { ...m, sel: 1 })}
                    onclick={() => void reveal(m.entry.path)}
                >
                    Show in Explorer
                </button>
            </div>
        {/if}
    </div>
</WindowAnimation>

<style>
    .page {
        height: 100vh;
        padding: 10px;
        box-sizing: border-box;
        background: transparent;
        overflow: hidden;
        display: flex;
        align-items: center;
        justify-content: center;
    }

    .panel {
        display: flex;
        flex-direction: column;
        gap: 8px;
        width: 100%;
        max-height: 100%;
    }

    .search-card {
        display: flex;
        align-items: center;
        gap: 10px;
        padding: 0 14px;
        height: 42px;
        flex-shrink: 0;
        background: var(--color-main-bg);
        backdrop-filter: blur(var(--blur-glass));
        border: 2px solid var(--color-border-subtle);
        border-radius: var(--radius-md);
        color: var(--color-text-tertiary);
    }

    .search-input {
        flex: 1;
        background: transparent;
        border: none;
        outline: none;
        color: var(--color-text-secondary);
        font-size: 12.5px;
        font-family: inherit;
    }

    .search-input::placeholder {
        color: var(--color-text-dim);
    }

    .search-input::-webkit-search-cancel-button {
        -webkit-appearance: none;
        appearance: none;
    }

    .clear-btn {
        display: flex;
        align-items: center;
        justify-content: center;
        flex-shrink: 0;
        padding: 2px;
        border: none;
        background: transparent;
        color: var(--color-text-dim);
        cursor: pointer;
        transition: color var(--transition-fast);
    }

    .clear-btn:hover {
        color: var(--color-text-secondary);
    }

    .list-card {
        display: flex;
        flex-direction: column;
        min-height: 0;
        overflow-y: auto;
        padding: 4px 0 6px 0;
        overscroll-behavior: contain;
        scrollbar-width: none;
        -ms-overflow-style: none;
    }

    .list-card::-webkit-scrollbar {
        display: none;
        width: 0;
        height: 0;
    }

    .list {
        display: flex;
        flex-direction: column;
        gap: 8px;
    }

    .empty {
        text-align: center;
        background: var(--color-main-bg);
        color: var(--color-text-dim);
        font-size: 12px;
        padding: 28px 12px;
        border: 2px solid var(--color-border-subtle);
        border-radius: var(--radius-md);
    }

    .calc-card {
        display: flex;
        align-items: baseline;
        gap: 10px;
        padding: 10px 14px;
        border: 2px solid transparent;
        border-radius: var(--radius-md);
        background: var(--color-main-bg);
        backdrop-filter: blur(var(--blur-glass));
        transition:
            border-color var(--transition-fast),
            background var(--transition-fast);
    }

    .calc-expr {
        font-size: 12.5px;
        color: var(--color-text-dim);
        white-space: nowrap;
        overflow: hidden;
        text-overflow: ellipsis;
    }

    .calc-value {
        margin-left: auto;
        font-size: 14px;
        font-weight: 600;
        color: var(--color-text-primary);
        white-space: nowrap;
    }

    .entry-card {
        display: flex;
        align-items: center;
        gap: 11px;
        width: 100%;
        padding: 8px 12px;
        border: 2px solid transparent;
        border-radius: var(--radius-md);
        background: var(--color-main-bg);
        backdrop-filter: blur(var(--blur-glass));
        color: inherit;
        font: inherit;
        text-align: left;
        cursor: pointer;
        transition:
            border-color var(--transition-fast),
            background var(--transition-fast);
    }

    .entry-card:hover {
        background: var(--color-button-bg-hover);
    }

    .entry-card.selected {
        border-color: var(--color-accent);
    }

    .entry-icon {
        width: 26px;
        height: 26px;
        flex-shrink: 0;
        border-radius: 4px;
        object-fit: contain;
    }

    .entry-icon.placeholder {
        background: var(--color-button-bg);
        border: 1px solid var(--color-border-subtle);
    }

    .entry-icon.kind {
        display: flex;
        align-items: center;
        justify-content: center;
        background: var(--color-button-bg);
        border: 1px solid var(--color-border-subtle);
        color: var(--color-text-dim);
    }

    .entry-icon.file-type {
        font-size: 8px;
        font-weight: 700;
        letter-spacing: 0.04em;
        border-color: transparent;
    }

    .entry-info {
        display: flex;
        flex-direction: column;
        gap: 2px;
        min-width: 0;
    }

    .entry-name {
        font-size: 13.5px;
        font-weight: 500;
        color: var(--color-text-primary);
        white-space: nowrap;
        overflow: hidden;
        text-overflow: ellipsis;
    }

    .entry-path {
        font-size: 11px;
        color: var(--color-text-dim);
        white-space: nowrap;
        overflow: hidden;
        text-overflow: ellipsis;
    }

    /* preview block, not another path line: tinted background + marked match */
    .entry-snippet {
        font-size: 11px;
        color: var(--color-text-secondary);
        background: var(--color-button-bg);
        border-radius: var(--radius-sm);
        padding: 2px 6px;
        white-space: nowrap;
        overflow: hidden;
        text-overflow: ellipsis;
    }

    .entry-snippet :global(mark) {
        background: var(--color-accent);
        color: var(--color-accent-text);
        border-radius: 2px;
        padding: 0 1px;
    }

    .ctx-menu {
        position: fixed;
        z-index: 10;
        display: flex;
        flex-direction: column;
        gap: 2px;
        padding: 4px;
        min-width: 170px;
        background: var(--color-main-bg);
        backdrop-filter: blur(var(--blur-glass));
        border: 2px solid var(--color-border-subtle);
        border-radius: var(--radius-md);
    }

    .ctx-item {
        padding: 8px 10px;
        border: none;
        border-radius: var(--radius-sm);
        background: transparent;
        color: var(--color-text-secondary);
        font-size: 13px;
        font-family: inherit;
        text-align: left;
        cursor: pointer;
        transition: background var(--transition-fast);
    }

    .ctx-item:hover,
    .ctx-item.selected {
        background: var(--color-button-bg);
        color: var(--color-text-primary);
    }
</style>
