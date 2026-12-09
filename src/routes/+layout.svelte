<script lang="ts">
    import { onMount } from "svelte";
    import "../global.css";
    import { listen, type UnlistenFn } from "@tauri-apps/api/event";
    import { getCurrentWindow } from "@tauri-apps/api/window";
    import { loadPreferences, setPreferences } from "$stores/preferences";
    import type { Preferences } from "$types/preferences";

    onMount(async () => {
        await loadPreferences();
    });

    onMount(() => {
        let unlisteners: UnlistenFn[] = [];

        (async () => {
            unlisteners = await Promise.all([
                listen<Preferences>("preferences-updated", (e) =>
                    setPreferences(e.payload),
                ),
            ]);
        })();

        return () => unlisteners.forEach((fn) => fn());
    });

    onMount(() => {
        const disableContextMenu = (e: MouseEvent) => {
            e.preventDefault();
        };

        document.addEventListener("contextmenu", disableContextMenu);

        return () => {
            document.removeEventListener("contextmenu", disableContextMenu);
        };
    });

    onMount(() => {
        const closeOnEscape = (e: KeyboardEvent) => {
            if (e.key !== "Escape") return;
            queueMicrotask(() => {
                if (!e.defaultPrevented) void getCurrentWindow().hide();
            });
        };

        window.addEventListener("keydown", closeOnEscape);

        return () => {
            window.removeEventListener("keydown", closeOnEscape);
        };
    });
</script>

<slot />

<style>
    :global(html, body) {
        width: 100%;
        margin: 0;
        padding: 0;
        background: transparent;
        overflow: hidden;
    }

    :global(*, *::before, *::after) {
        box-sizing: border-box;
        margin: 0;
        padding: 0;
    }

    :global(body) {
        font-family:
            "SF Pro Display",
            -apple-system,
            "Segoe UI Variable",
            "Segoe UI",
            sans-serif;
        -webkit-font-smoothing: antialiased;
    }
</style>
