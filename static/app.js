(function () {
    const body = document.body;
    const status = document.getElementById("status");
    const form = document.getElementById("generateForm");
    const generateBtn = document.getElementById("generateBtn");
    const downloadAllBtn = document.getElementById("downloadAllBtn");
    const clearAllBtn = document.getElementById("clearAllBtn");
    const gallery = document.getElementById("gallery");
    const currentPreview = document.getElementById("currentPreview");
    const stageArt = document.getElementById("stageArt");
    const previewSize = document.getElementById("previewSize");
    const FORM_STATE = "avatar-form-state";
    const PENDING_STATUS = "avatar-pending-status";
    const SETS = ["set1", "set2", "set3", "set4", "set5"];
    const BACKGROUNDS = ["bg1", "bg2", "none"];

    function setStatus(text, isError) {
        status.textContent = text;
        status.classList.toggle("error", Boolean(isError));
    }

    // Only page copy reaches the live region. A browser network failure reads
    // "Failed to fetch" in English on the pt-BR page, and the worker answers in
    // English too, so anything this file did not type itself falls back to the
    // translated generic message.
    function pageError(message) {
        const error = new Error(message);
        error.pageText = true;
        return error;
    }

    function statusText(error) {
        return error && error.pageText ? error.message : body.dataset.msgError;
    }

    function valueOf(id) {
        return document.getElementById(id).value;
    }

    // Browser validation bubbles ignore the page language, so the two ranged
    // fields carry the translated message themselves.
    function bindTranslatedValidity() {
        const messages = {
            count: body.dataset.msgInvalid,
            ttl_days: body.dataset.msgTtlInvalid,
        };
        Object.keys(messages).forEach(function (id) {
            const field = document.getElementById(id);
            if (!field) return;
            field.addEventListener("invalid", function () {
                field.setCustomValidity(messages[id] || "");
            });
            field.addEventListener("input", function () {
                field.setCustomValidity("");
            });
        });
    }

    function saveFormState() {
        const state = {
            set: valueOf("set"),
            background: valueOf("background"),
            seed: document.getElementById("seed").value,
            count: valueOf("count"),
            size: valueOf("size"),
            ttl: valueOf("ttl_days"),
        };
        try {
            sessionStorage.setItem(FORM_STATE, JSON.stringify(state));
        } catch (ignore) {}
    }

    // The page reloads after a batch, so the controls come back from the last
    // submission instead of the template defaults.
    function restoreFormState() {
        let state = null;
        try {
            state = JSON.parse(sessionStorage.getItem(FORM_STATE) || "null");
        } catch (ignore) {
            state = null;
        }
        if (!state) return;

        if (SETS.indexOf(state.set) >= 0) document.getElementById("set").value = state.set;
        if (BACKGROUNDS.indexOf(state.background) >= 0) {
            document.getElementById("background").value = state.background;
        }
        if (typeof state.seed === "string") document.getElementById("seed").value = state.seed;
        if (state.count) document.getElementById("count").value = state.count;
        if (state.ttl) document.getElementById("ttl_days").value = state.ttl;

        const size = document.getElementById("size");
        const known = Array.prototype.some.call(size.options, function (option) {
            return option.value === state.size;
        });
        if (known) size.value = state.size;
    }

    function reloadWithMessage(message) {
        saveFormState();
        try {
            sessionStorage.setItem(PENDING_STATUS, message);
        } catch (ignore) {}
        window.location.reload();
    }

    // A live region created empty and filled after load is announced; text
    // shipped with the HTML is not.
    function announcePendingStatus() {
        let message = null;
        try {
            message = sessionStorage.getItem(PENDING_STATUS);
            sessionStorage.removeItem(PENDING_STATUS);
        } catch (ignore) {
            return;
        }
        if (message) setStatus(message, false);
    }

    function previewPath(set, background, size) {
        const params = new URLSearchParams({ set: set, background: background, size: String(size) });
        return "/preview?" + params.toString();
    }

    function trackPreviewErrors() {
        document.querySelectorAll(".tile img").forEach(function (image) {
            image.dataset.defaultAlt = image.alt;
            image.addEventListener("error", function () {
                const tile = image.closest(".tile");
                image.classList.add("unavailable");
                tile.classList.add("unavailable");
                tile.dataset.previewError = body.dataset.msgPreviewUnavailable;
            });
            image.addEventListener("load", function () {
                const tile = image.closest(".tile");
                image.classList.remove("unavailable");
                tile.classList.remove("unavailable");
                delete tile.dataset.previewError;
            });
        });
    }

    function updatePreviews() {
        const selectedSet = valueOf("set");
        const selectedBackground = valueOf("background");

        document.querySelectorAll("#setPreview [data-set]").forEach(function (tile) {
            tile.setAttribute("aria-pressed", String(tile.dataset.set === selectedSet));
        });

        document.querySelectorAll("#bgPreview [data-background]").forEach(function (tile) {
            tile.setAttribute("aria-pressed", String(tile.dataset.background === selectedBackground));
        });

        currentPreview.src = previewPath(selectedSet, selectedBackground, 848);
        previewSize.textContent = valueOf("size") + " × " + valueOf("size") + " px";
        stageArt.setAttribute("aria-busy", "true");
    }

    async function generate(event) {
        event.preventDefault();
        const countField = document.getElementById("count");
        const count = parseInt(valueOf("count"), 10);
        const ttl = parseInt(valueOf("ttl_days"), 10);

        if (!Number.isFinite(count) || count < 1 || count > 50) {
            countField.setAttribute("aria-invalid", "true");
            countField.setAttribute("aria-describedby", "count-hint status");
            setStatus(body.dataset.msgInvalid, true);
            countField.focus();
            return;
        }
        countField.removeAttribute("aria-invalid");
        countField.setAttribute("aria-describedby", "count-hint");
        const payload = {
            count: count,
            seed: valueOf("seed").trim() || null,
            set: valueOf("set"),
            background: valueOf("background"),
            size: parseInt(valueOf("size"), 10),
            ttl_days: Number.isFinite(ttl) ? ttl : 1,
        };

        generateBtn.disabled = true;
        generateBtn.setAttribute("aria-busy", "true");
        setStatus(body.dataset.msgGenerating, false);
        try {
            const response = await fetch("/generate", {
                method: "POST",
                headers: { "Content-Type": "application/json" },
                body: JSON.stringify(payload),
            });
            if (!response.ok) {
                // The worker's "error" field is English; the page names the
                // rate limit itself and uses its own copy for everything else.
                throw pageError(
                    response.status === 429 ? body.dataset.msgRateLimited : body.dataset.msgError
                );
            }
            reloadWithMessage(body.dataset.msgGenerated);
        } catch (error) {
            setStatus(statusText(error), true);
            generateBtn.disabled = false;
            generateBtn.removeAttribute("aria-busy");
        }
    }

    function confirmDelete(button) {
        const seed = button.dataset.seed || "";
        return window.confirm((body.dataset.confirmDelete || "").replace("{seed}", seed));
    }

    async function removeAvatar(button) {
        const id = button.dataset.delete;
        if (!confirmDelete(button)) return;
        try {
            const response = await fetch("/avatar/" + encodeURIComponent(id), { method: "DELETE" });
            if (!response.ok) throw pageError(body.dataset.msgError);
            const card = gallery.querySelector('.card[data-id="' + CSS.escape(id) + '"]');
            if (card) card.remove();
            const remaining = gallery.querySelector(".card");
            if (!remaining) {
                reloadWithMessage(body.dataset.msgDeleted);
                return;
            }
            setStatus(body.dataset.msgDeleted, false);
            const next = card && card.nextElementSibling;
            const goal = (next || remaining).querySelector(".remove");
            if (goal) goal.focus();
        } catch (error) {
            setStatus(statusText(error), true);
        }
    }

    async function clearAll() {
        if (!window.confirm(body.dataset.confirmClear)) return;
        try {
            const response = await fetch("/clear-all", { method: "POST" });
            if (!response.ok) throw pageError(body.dataset.msgError);
            reloadWithMessage(body.dataset.msgCleared);
        } catch (error) {
            setStatus(statusText(error), true);
        }
    }

    // A known limit travels as a typed body, so the page names the cap and the
    // way out instead of the generic error: retrying cannot shrink a session.
    async function archiveError(response) {
        if (response.status === 404) return body.dataset.msgArchiveEmpty;
        if (response.status === 429) return body.dataset.msgRateLimited;
        const template = body.dataset.msgArchiveOverCap;
        if (response.status === 503 && template) {
            let payload = null;
            try {
                payload = await response.json();
            } catch {
                payload = null;
            }
            if (payload && payload.code === "archive_over_cap") {
                return template.replace("{cap}", String(payload.cap));
            }
        }
        return body.dataset.msgError;
    }

    // Keeping the page: a plain navigation to /download-all would replace the
    // UI with the bare 404 text when the session is empty.
    async function downloadArchive() {
        downloadAllBtn.disabled = true;
        try {
            const response = await fetch("/download-all");
            if (!response.ok) {
                throw pageError(await archiveError(response));
            }
            const blob = await response.blob();
            const href = URL.createObjectURL(blob);
            const link = document.createElement("a");
            link.href = href;
            link.download = "avatars.zip";
            document.body.appendChild(link);
            link.click();
            link.remove();
            URL.revokeObjectURL(href);
            setStatus(body.dataset.msgArchiveReady, false);
        } catch (error) {
            setStatus(statusText(error), true);
        } finally {
            downloadAllBtn.disabled = false;
        }
    }

    currentPreview.addEventListener("load", function () {
        stageArt.setAttribute("aria-busy", "false");
        stageArt.classList.remove("unavailable");
    });
    currentPreview.addEventListener("error", function () {
        stageArt.setAttribute("aria-busy", "false");
        stageArt.classList.add("unavailable");
    });

    document.getElementById("size").addEventListener("change", function () {
        updatePreviews();
        saveFormState();
    });
    document.getElementById("setPreview").addEventListener("click", function (event) {
        const tile = event.target.closest("[data-set]");
        if (tile) {
            document.getElementById("set").value = tile.dataset.set;
            updatePreviews();
            saveFormState();
        }
    });
    document.getElementById("bgPreview").addEventListener("click", function (event) {
        const tile = event.target.closest("[data-background]");
        if (tile) {
            document.getElementById("background").value = tile.dataset.background;
            updatePreviews();
            saveFormState();
        }
    });
    form.addEventListener("input", saveFormState);
    form.addEventListener("change", saveFormState);

    restoreFormState();
    trackPreviewErrors();
    bindTranslatedValidity();
    updatePreviews();
    announcePendingStatus();

    // With the Leptos bundle loaded the form submits through the server
    // function; without it this handler is the one that speaks JSON.
    form.addEventListener("submit", function (event) {
        if (form.dataset.serverFn === "leptos") return;
        generate(event);
    });

    // Same guard for the language buttons: the hydrated Leptos island owns
    // them, and the plain page (no bundle) needs this handler.
    document.querySelectorAll("nav.lang button[data-lang]").forEach(function (button) {
        button.addEventListener("click", function () {
            if (form.dataset.serverFn === "leptos") return;
            document.cookie = "lang=" + button.dataset.lang + "; Path=/; Max-Age=31536000; SameSite=Lax";
            window.location.reload();
        });
    });
    downloadAllBtn.addEventListener("click", downloadArchive);
    clearAllBtn.addEventListener("click", clearAll);
    gallery.addEventListener("click", function (event) {
        const button = event.target.closest("[data-delete]");
        if (button) removeAvatar(button);
    });
})();
