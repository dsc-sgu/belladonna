(() => {
    "use strict";

    const origin = "https://mco.nalog.ru";
    const limit = 10;
    const interval = 3200;
    const authPath = "/api/v1/auth";
    const empty = Symbol("empty response");
    const stores = ["receipts", "fiscalData", "brands", "receiptPageMetadata",
        "notifications", "notificationPageMetadata", "account", "partnerImages", "unavailable"];

    class HttpError extends Error {
        constructor(path, response) {
            const retryAfter = response.headers.get("Retry-After");
            super(`${path} — HTTP ${response.status}${retryAfter ? ` (Retry-After: ${retryAfter})` : ""}`);
            this.status = response.status;
        }
    }

    function wait(ms, signal) {
        signal.throwIfAborted();
        if (ms <= 0) return;
        return new Promise((resolve, reject) => {
            const timer = setTimeout(() => {
                signal.removeEventListener("abort", cancel);
                resolve();
            }, ms);
            function cancel() {
                clearTimeout(timer);
                reject(signal.reason);
            }
            signal.addEventListener("abort", cancel, { once: true });
        });
    }

    function createTransport({ endpoint = origin, delay = interval, extraHeaders } = {}) {
        let lastRequest = -Infinity;
        return async function request(path, signal, { body, token, image } = {}) {
            await wait(lastRequest + delay - performance.now(), signal);
            signal.throwIfAborted();
            const url = new URL(path, endpoint);
            if (url.origin !== endpoint || !url.pathname.startsWith("/api/")) {
                throw new Error("Неожиданный адрес API");
            }
            const headers = new Headers({ ...extraHeaders, Accept: image ? "image/*" : "application/json" });
            if (token) headers.set("Authorization", `Bearer ${token}`);
            if (body !== undefined) headers.set("Content-Type", "application/json;charset=utf-8");
            lastRequest = performance.now();
            let response;
            try {
                response = await fetch(url, {
                    method: body === undefined ? "GET" : "POST",
                    body: body === undefined ? undefined : JSON.stringify(body),
                    headers,
                    credentials: "same-origin",
                    cache: "no-store",
                    redirect: "error",
                    signal: AbortSignal.any([signal, AbortSignal.timeout(30000)]),
                });
            } catch {
                signal.throwIfAborted();
                throw new Error(`${url.pathname} — ошибка связи или тайм-аут`);
            }
            if (!response.ok) throw new HttpError(url.pathname, response);
            if (response.status === 204) return empty;
            if (image) {
                const blob = await response.blob();
                if (!blob.type.startsWith("image/")) throw new Error("ФНС вернула ответ вместо изображения");
                if (typeof Buffer !== "undefined") {
                    return `data:${blob.type};base64,${Buffer.from(await blob.arrayBuffer()).toString("base64")}`;
                }
                return new Promise((resolve, reject) => {
                    const reader = new FileReader();
                    reader.onload = () => resolve(reader.result);
                    reader.onerror = () => reject(new Error("Ошибка чтения изображения"));
                    reader.readAsDataURL(blob);
                });
            }
            try {
                return await response.json();
            } catch {
                signal.throwIfAborted();
                throw new Error(`${url.pathname} — ответ не удалось прочитать как JSON`);
            }
        };
    }

    async function synchronize(archive, api, { signal, refreshDetails, progress = {}, report = () => {} }) {
        async function scanPages(kind) {
            const receipts = kind === "receipts";
            const metadataStore = receipts ? "receiptPageMetadata" : "notificationPageMetadata";
            const seen = new Set();
            const offsets = new Set();
            let offset = 0;
            let hasMore;
            do {
                const page = receipts
                    ? await api("/api/v1/receipt", signal, { body: {
                        limit, offset, dateFrom: null, dateTo: null, orderBy: "CREATED_DATE:DESC",
                        inn: null, kktOwner: "",
                    } })
                    : await api(`/api/v1/notification/list?limit=${limit}&offset=${offset}`, signal);
                const { receipts: receiptRows, brands, content, ...metadata } = Object(page);
                const records = receipts ? receiptRows : content;
                hasMore = metadata.hasMore;
                if (!Array.isArray(records) || typeof hasMore !== "boolean" ||
                    (receipts && !Array.isArray(brands)) || (hasMore && !records.length)) {
                    throw new Error(`${kind} — неожиданный ответ страницы ${offset}`);
                }
                const rows = [];
                const keys = [];
                for (const record of records) {
                    const key = receipts ? record?.key : record?.id;
                    if (!["number", "string"].includes(typeof key) || key === "") {
                        throw new Error(`${kind} — запись без идентификатора на смещении ${offset}`);
                    }
                    const id = String(key);
                    if (seen.has(id)) throw new Error(`${kind} — страницы пересеклись. Повторите синхронизацию`);
                    seen.add(id);
                    keys.push(id);
                    rows.push([kind, id, record]);
                }
                const brandIds = [];
                if (receipts) {
                    for (const brand of brands) {
                        if (brand?.id == null) throw new Error("Бренд без идентификатора");
                        brandIds.push(String(brand.id));
                        rows.push(["brands", String(brand.id), brand]);
                    }
                }
                rows.push([metadataStore, offset, { metadata, keys, ...(receipts && { brandIds }) }]);
                let next = offset + records.length;
                if (!receipts && hasMore) {
                    const { currentOffset, currentLimit } = metadata;
                    if (currentOffset !== offset || !Number.isSafeInteger(currentLimit) || currentLimit < 1) {
                        throw new Error("Некорректное смещение страницы уведомлений");
                    }
                    next = currentOffset + currentLimit;
                }
                await archive.write(rows);
                offsets.add(offset);
                progress[kind] = seen.size;
                if (receipts && Number.isSafeInteger(metadata.totalCount) && metadata.totalCount >= seen.size) {
                    progress.receiptTotal = metadata.totalCount;
                }
                report(progress);
                offset = next;
            } while (hasMore);
            const oldOffsets = await archive.keys(metadataStore);
            const stale = oldOffsets.filter(key => !offsets.has(key)).map(key => [metadataStore, key]);
            if (stale.length) await archive.write([], stale);
            return seen;
        }

        async function syncAccount() {
            const sources = {
                profile: "/api/v1/user/profile",
                identifiers: "/api/v1/identifiers",
                notificationCount: "/api/v1/notification/count",
                partners: "/api/v1/partner",
            };
            async function collect(action) {
                try {
                    await action();
                } catch (error) {
                    if (signal.aborted || [401, 403, 429].includes(error.status)) throw error;
                    progress.accountErrors.push(error.message);
                    report(progress);
                }
            }

            for (const [key, path] of Object.entries(sources)) {
                await collect(async () => {
                    const data = await api(path, signal);
                    if (data === empty) throw new Error(`${path} — пустой ответ`);
                    if (key === "partners" && !Array.isArray(data?.partners)) throw new Error("Неожиданный ответ списка партнёров");
                    await archive.write([["account", key, data]]);
                });
            }
            await collect(() => scanPages("notifications"));

            const { partners = [] } = await archive.read("account", "partners") ?? {};
            for (const partner of partners) {
                if (!partner?.partnerCode) continue;
                for (const size of ["image", "image/full"]) {
                    const key = `${partner.partnerCode}/${size}`;
                    if (await archive.read("partnerImages", key)) continue;
                    const path = `/api/v1/partner/${encodeURIComponent(partner.partnerCode)}/${size}`;
                    await collect(async () => {
                        try {
                            const data = await api(path, signal, { image: true });
                            if (data !== empty) await archive.write([["partnerImages", key, data]]);
                        } catch (error) {
                            if (!(error instanceof HttpError) || ![404, 410].includes(error.status)) throw error;
                        }
                    });
                }
            }
        }

        async function syncFiscalData(keys) {
            const downloaded = new Set(await archive.keys("fiscalData"));
            progress.details = 0;
            progress.unavailable = 0;
            for (const key of keys) {
                signal.throwIfAborted();
                if (!refreshDetails && downloaded.has(key)) {
                    progress.details++;
                    report(progress);
                    continue;
                }
                let problem;
                let data;
                try {
                    data = await api("/api/v1/receipt/fiscal_data", signal, { body: { key } });
                    if (data === empty || data === null) problem = "ФНС вернула пустой ответ";
                    else if (!data || typeof data !== "object" || Array.isArray(data) ||
                        !("fiscalDocumentNumber" in data || "fiscalDriveNumber" in data || Array.isArray(data.items))) {
                        throw new Error("Неожиданный формат фискальных данных");
                    }
                } catch (error) {
                    if (!(error instanceof HttpError) || ![404, 410, 422].includes(error.status)) throw error;
                    problem = error.message;
                }
                if (problem) {
                    await archive.write([["unavailable", key, { message: problem, checkedAt: new Date().toISOString() }]]);
                    progress.unavailable++;
                } else {
                    await archive.write([["fiscalData", key, data]], [["unavailable", key]]);
                    progress.details++;
                }
                report(progress);
            }
        }

        progress.stage = "список чеков";
        report(progress);
        const keys = await scanPages("receipts");
        progress.stage = "данные аккаунта";
        progress.accountErrors = [];
        report(progress);
        await syncAccount();
        progress.stage = "фискальные данные";
        report(progress);
        await syncFiscalData(keys);
        progress.stage = progress.unavailable || progress.accountErrors.length ? "частично завершено" : "готово";
        report(progress);
        return structuredClone(progress);
    }

    if (typeof module === "object" && module.exports) {
        module.exports = { createTransport, HttpError, origin, stores, synchronize };
        return;
    }
    if (location.origin !== origin) throw new Error(`Откройте ${origin}`);
    if (window.mcoExport) return;

    const request = createTransport();
    let session;
    let active;
    let progress = { stage: "ожидание" };
    let archivePhone;

    function normalizePhone(value) {
        if (!value) throw new Error("Вход отменён");
        const digits = String(value).replace(/[+\s()-]/g, "");
        const phone = digits.length === 10 ? `7${digits}` : digits.replace(/^8/, "7");
        if (!/^7\d{10}$/.test(phone)) throw new Error("Введите российский номер телефона");
        return phone;
    }

    function deviceInfo() {
        const key = "mco-export.sourceDeviceId";
        const sourceDeviceId = localStorage.getItem(key) || crypto.randomUUID();
        localStorage.setItem(key, sourceDeviceId);
        return { sourceDeviceId, sourceType: "WEB", appVersion: "1.0.0",
            metaDetails: { userAgent: navigator.userAgent } };
    }

    function solveCaptcha(signal) {
        if (!window.smartCaptcha) {
            throw new Error("SmartCaptcha ещё не загрузилась. Проверьте, что на сайте виджет доступен");
        }
        return new Promise((resolve, reject) => {
            const dialog = document.createElement("dialog");
            const label = document.createElement("p");
            const widget = document.createElement("div");
            const cancel = document.createElement("button");
            label.textContent = "Подтвердите запрос кода в SmartCaptcha ФНС";
            cancel.textContent = "Отмена";
            Object.assign(dialog.style, {
                position: "fixed", inset: "1rem 1rem auto auto", margin: "0", zIndex: "1000",
            });
            dialog.append(label, widget, cancel);
            document.body.append(dialog);
            let id;
            function cleanup() {
                signal.removeEventListener("abort", abort);
                if (id != null) window.smartCaptcha.destroy(id);
                dialog.remove();
            }
            function abort() {
                cleanup();
                reject(signal.reason ?? new DOMException("Вход отменён", "AbortError"));
            }
            signal.addEventListener("abort", abort, { once: true });
            cancel.addEventListener("click", abort);
            dialog.addEventListener("cancel", event => {
                event.preventDefault();
                abort();
            });
            try {
                signal.throwIfAborted();
                dialog.show();
                id = window.smartCaptcha.render(widget, {
                    sitekey: "hfU4TD7fJUI7XcP5qRphKWgnIR5t9gXAxTRqdQJk",
                    callback: token => {
                        if (!token) return;
                        cleanup();
                        resolve(token);
                    },
                });
                if (id == null) throw new Error("Не удалось открыть SmartCaptcha");
            } catch (error) {
                cleanup();
                reject(error);
            }
        });
    }

    function setSession(phone, result, previousRefreshToken) {
        if (typeof result?.token !== "string" || !result.token) {
            throw new Error("ФНС не выдала токен входа");
        }
        session = {
            phone,
            token: result.token,
            refreshToken: result.refreshToken || previousRefreshToken,
        };
        archivePhone = phone;
    }

    async function login(phone, signal) {
        progress.stage = "вход";
        if (!confirm("Для входа ФНС запрашивает согласие на обработку персональных данных. Продолжить с этим номером?")) {
            throw new DOMException("Вход отменён", "AbortError");
        }
        const device = deviceInfo();
        const captchaToken = await solveCaptcha(signal);
        const challenge = await request("/api/v2/auth/challenge/phone/start", signal, {
            body: { phone, captchaToken, deviceInfo: device },
        });
        if (typeof challenge?.challengeToken !== "string" || !challenge.challengeToken) {
            throw new Error("ФНС не вернула запрос на подтверждение входа");
        }
        if (challenge.sendCodeVerifyStatus === "TELEGRAM_NOT_PRESENT") {
            throw new Error("ФНС требует сначала подключить Telegram в штатной форме входа");
        }
        const channel = { SMS: "из SMS", EMAIL: "из письма", TELEGRAM: "из Telegram" };
        const code = prompt(`Введите код ${channel[challenge.sendCodeVerifyStatus] ?? "подтверждения ФНС"}`)?.trim();
        if (!code) throw new DOMException("Вход отменён", "AbortError");
        const result = await request(`${authPath}/challenge/phone/verify`, signal, {
            body: { phone, code, challengeToken: challenge.challengeToken, deviceInfo: device },
        });
        setSession(phone, result);
    }

    async function api(path, signal, options) {
        try {
            return await request(path, signal, { ...options, token: session.token });
        } catch (error) {
            if (!(error instanceof HttpError) || error.status !== 401) throw error;
            const { phone, refreshToken } = session;
            session = undefined;
            if (!refreshToken) throw error;
            const result = await request(`${authPath}/token`, signal, {
                body: { refreshToken, deviceInfo: deviceInfo() },
            });
            setSession(phone, result, refreshToken);
            try {
                return await request(path, signal, { ...options, token: session.token });
            } catch (retryError) {
                if (retryError.status === 401) session = undefined;
                throw retryError;
            }
        }
    }

    function idb(request) {
        return new Promise((resolve, reject) => {
            request.onsuccess = () => resolve(request.result);
            request.onerror = () => reject(request.error);
        });
    }

    async function openArchive(phone) {
        const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(phone));
        const name = "mco-export-" + Array.from(new Uint8Array(digest), byte => byte.toString(16).padStart(2, "0")).join("");
        const request = indexedDB.open(name, 1);
        request.onupgradeneeded = () => {
            for (const store of stores) request.result.createObjectStore(store);
        };
        return idb(request);
    }

    function write(db, rows, deletes = []) {
        const names = [...new Set([...rows, ...deletes].map(([store]) => store))];
        const tx = db.transaction(names, "readwrite");
        return new Promise((resolve, reject) => {
            tx.oncomplete = () => resolve();
            tx.onabort = () => reject(tx.error ?? new Error("Запись архива прервана"));
            try {
                for (const [store, key, value] of rows) tx.objectStore(store).put(value, key);
                for (const [store, key] of deletes) tx.objectStore(store).delete(key);
            } catch (error) {
                tx.abort();
                reject(error);
            }
        });
    }

    function read(db, store, key) {
        return idb(db.transaction(store).objectStore(store).get(key));
    }

    async function sync(phone, signal, refreshDetails) {
        if (session?.phone !== phone) await login(phone, signal);
        const db = await openArchive(phone);
        try {
            return await navigator.locks.request(db.name, { ifAvailable: true }, async lock => {
                signal.throwIfAborted();
                if (!lock) throw new Error("Этот архив уже синхронизируется в другой вкладке");
                const archive = {
                    write: (rows, deletes) => write(db, rows, deletes),
                    read: (store, key) => read(db, store, key),
                    keys: store => idb(db.transaction(store).objectStore(store).getAllKeys()),
                };
                return synchronize(archive, api, { signal, refreshDetails, progress });
            });
        } finally {
            db.close();
        }
    }

    async function save(phone) {
        const db = await openArchive(normalizePhone(phone ?? archivePhone ?? prompt("Номер телефона для выбора архива")));
        let entries;
        try {
            const tx = db.transaction(stores);
            entries = await Promise.all(stores.map(async name => {
                const store = tx.objectStore(name);
                const [keys, values] = await Promise.all([idb(store.getAllKeys()), idb(store.getAll())]);
                return [name, Object.fromEntries(keys.map((key, index) => [key, values[index]]))];
            }));
        } finally {
            db.close();
        }
        const data = { version: 1, exportedAt: new Date().toISOString(), ...Object.fromEntries(entries) };
        const url = URL.createObjectURL(new Blob([JSON.stringify(data)], { type: "application/json" }));
        const link = document.createElement("a");
        link.href = url;
        link.download = `mco-${data.exportedAt.replace(/[:.]/g, "-")}.json`;
        document.body.append(link);
        link.click();
        link.remove();
        setTimeout(() => URL.revokeObjectURL(url), 10000);
    }

    window.mcoExport = Object.freeze({
        async run({ phone, refreshDetails = false } = {}) {
            if (active) throw new Error("Синхронизация уже запущена");
            const number = normalizePhone(phone ?? session?.phone ?? archivePhone ?? prompt("Номер телефона для входа в ФНС"));
            const controller = new AbortController();
            active = controller;
            progress = {};
            try {
                const result = await sync(number, controller.signal, refreshDetails);
                console.info("Мои чеки онлайн", result);
                return result;
            } catch (error) {
                progress.stage = error.name === "AbortError" ? "остановлено" : "ошибка";
                progress.error = error.message;
                throw error;
            } finally {
                active = undefined;
            }
        },
        status: () => structuredClone(progress),
        stop: () => active?.abort(),
        save,
    });
    console.info("Мои чеки онлайн — запустите mcoExport.run()");
})();
