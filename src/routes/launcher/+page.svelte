<script lang="ts">
    import { invoke } from "@tauri-apps/api/core";
    import { onMount, onDestroy } from "svelte";
    import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
    import { Folder, File as FileIcon } from "@lucide/svelte";
    import WindowAnimation from "$components/WindowAnimation.svelte";

    interface LauncherEntry {
        name: string;
        path: string;
        kind: "app" | "dir" | "file";
        icon?: string | null;
    }

    let query = "";
    let entries: LauncherEntry[] | null = null;
    let entriesRequested = false;
    let selected = 0;
    let calc: string | null = null;
    let calcSeq = 0;
    let input: HTMLInputElement;
    let unlisten: () => void;

    $: needle = query.trim().toLowerCase();
    $: results = needle && entries
        ? entries.filter(
              (e) =>
                  e.name.toLowerCase().includes(needle) ||
                  e.path.toLowerCase().includes(needle),
          )
        : [];

    // One scan per session (app icons + file walk), retried if it failed.
    async function ensureEntries() {
        if (entriesRequested) return;
        entriesRequested = true;
        const list = await invoke<LauncherEntry[]>("get_launcher_entries").catch(() => null);
        if (list) {
            entries = list;
        } else {
            entriesRequested = false;
        }
    }

    async function onQueryInput(e: Event) {
        const q = (e.target as HTMLInputElement).value.trim();
        selected = 0;
        ensureEntries();

        // Only arithmetic-looking input is worth an IPC round-trip.
        const seq = ++calcSeq;
        if (!q || !/[+\-*/^]/.test(q) || !/\d/.test(q)) {
            calc = null;
            return;
        }
        const result = await invoke<string | null>("evaluate_expression", { expr: q });
        if (seq === calcSeq) calc = result;
    }

    async function onKeydown(e: KeyboardEvent) {
        if (e.key === "ArrowDown") {
            e.preventDefault();
            if (results.length) selected = Math.min(selected + 1, results.length - 1);
        } else if (e.key === "ArrowUp") {
            e.preventDefault();
            selected = Math.max(selected - 1, 0);
        } else if (e.key === "Enter") {
            const entry = results[selected];
            if (entry) launch(entry);
        } else if (e.key === "Escape") {
            await getCurrentWebviewWindow().hide();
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

    function onFocus() {
        input?.focus();
    }

    onMount(async () => {
        unlisten = await getCurrentWebviewWindow().listen("window-opened", () => {
            query = "";
            calc = null;
            input?.focus();
        });
        window.addEventListener("focus", onFocus);
        input?.focus();
    });

    onDestroy(() => {
        unlisten?.();
        window.removeEventListener("focus", onFocus);
    });
</script>

<WindowAnimation>
    <div class="page">
        <div class="shell">
            <input
                class="search-input"
                type="text"
                placeholder="Search apps, files and folders — or type math…"
                aria-label="Search apps, files and folders"
                bind:value={query}
                bind:this={input}
                on:input={onQueryInput}
                on:keydown={onKeydown}
            />

            {#if needle}
                <section class="results">
                    {#if calc}
                        <div class="calc-row">
                            <span class="calc-expr">{query}</span>
                            <span class="calc-value">= {calc}</span>
                        </div>
                    {/if}

                    {#each results as entry, i}
                        <button
                            class="entry-item"
                            class:selected={i === selected}
                            type="button"
                            on:click={() => launch(entry)}
                            on:mouseenter={() => (selected = i)}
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
                                <span class="entry-icon kind"><FileIcon size={15} /></span>
                            {/if}
                            <span class="entry-info">
                                <span class="entry-name">{entry.name}</span>
                                <span class="entry-path">{entry.path}</span>
                            </span>
                        </button>
                    {/each}

                    {#if entries !== null && results.length === 0 && calc === null}
                        <div class="state-msg">No results</div>
                    {/if}
                </section>
            {:else}
                <div class="hint">
                    Type to search apps, files and folders.<br />
                    Arithmetic like <span class="mono">(2+3)*4</span> shows a result.
                </div>
            {/if}
        </div>
    </div>
</WindowAnimation>

<style>
    .page {
        display: flex;
        flex-direction: column;
        height: 100vh;
        padding: 20px;
        background: transparent;
    }

    .shell {
        flex: 1;
        min-height: 0;
        display: flex;
        flex-direction: column;
        gap: 12px;
        padding: 16px;
        background: var(--color-main-bg);
        backdrop-filter: blur(var(--blur-glass));
        border: 2px solid var(--color-border-subtle);
        border-radius: var(--radius-md);
        color: white;
    }

    .search-input {
        width: 100%;
        flex-shrink: 0;
        padding: 11px 14px;
        border: 1px solid var(--color-border-medium);
        border-radius: var(--radius-sm);
        background: var(--color-button-bg);
        color: var(--color-text-primary);
        font-size: 14px;
        font-family: inherit;
        transition: border-color var(--transition-fast);
    }

    .search-input::placeholder {
        color: var(--color-text-dim);
    }

    .search-input:focus {
        outline: none;
        border-color: var(--color-accent-border);
    }

    .hint {
        flex: 1;
        display: flex;
        flex-direction: column;
        align-items: center;
        justify-content: center;
        gap: 6px;
        text-align: center;
        font-size: 12.5px;
        line-height: 1.6;
        color: var(--color-text-dim);
    }

    .mono {
        font-family: ui-monospace, monospace;
        color: var(--color-text-secondary);
    }

    .results {
        flex: 1;
        min-height: 0;
        display: flex;
        flex-direction: column;
        gap: 2px;
        margin: 0 -6px;
        overflow-y: auto;
        scrollbar-width: none;
    }

    .results::-webkit-scrollbar {
        display: none;
    }

    .calc-row {
        display: flex;
        align-items: baseline;
        gap: 10px;
        flex-shrink: 0;
        padding: 10px 12px;
        border: 1px solid var(--color-border-subtle);
        border-radius: var(--radius-sm);
        background: var(--color-button-bg);
    }

    .calc-expr {
        font-size: 13px;
        color: var(--color-text-dim);
        white-space: nowrap;
        overflow: hidden;
        text-overflow: ellipsis;
    }

    .calc-value {
        margin-left: auto;
        font-size: 15px;
        font-weight: 600;
        color: var(--color-text-primary);
        white-space: nowrap;
    }

    .entry-item {
        display: flex;
        align-items: center;
        gap: 11px;
        width: 100%;
        flex-shrink: 0;
        padding: 8px 12px;
        border: none;
        border-radius: var(--radius-sm);
        background: transparent;
        text-align: left;
        cursor: pointer;
        transition: background var(--transition-fast);
    }

    .entry-item:hover,
    .entry-item.selected {
        background: var(--color-button-bg-hover);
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

    .entry-info {
        display: flex;
        flex-direction: column;
        gap: 2px;
        min-width: 0;
    }

    .entry-name {
        font-size: 13.5px;
        font-weight: 500;
        color: var(--color-text-secondary);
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

    .state-msg {
        padding: 16px 12px;
        text-align: center;
        font-size: 12.5px;
        color: var(--color-text-dim);
    }
</style>
