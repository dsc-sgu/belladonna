#!/usr/bin/env node

import { randomUUID } from "node:crypto";
import { existsSync, mkdirSync, realpathSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { firefox } from "playwright";

import core from "./mco-export.js";

const { createTransport, HttpError, origin, stores, synchronize } = core;

export async function signIn(signal, endpoint = origin) {
    const browser = await firefox.launch({ headless: false });
    const close = () => browser.close().catch(() => {});
    signal.addEventListener("abort", close, { once: true });
    try {
        signal.throwIfAborted();
        const page = await browser.newPage({ locale: "ru-RU" });
        await page.goto(new URL("/login", endpoint).href, { waitUntil: "domcontentloaded" });
        const handle = await page.waitForFunction(expectedOrigin => {
            if (location.origin !== expectedOrigin) return false;
            const storage = localStorage.getItem("auth.token.store") === "true" ? localStorage : sessionStorage;
            const token = storage.getItem("auth.token");
            const sourceDeviceId = localStorage.getItem("sourceDeviceId");
            if (!token || !sourceDeviceId) return false;
            return {
                token,
                refreshToken: storage.getItem("refresh.token"),
                deviceInfo: {
                    sourceDeviceId, sourceType: "WEB", appVersion: "1.0.0",
                    metaDetails: { userAgent: navigator.userAgent },
                },
            };
        }, endpoint, { timeout: 10 * 60 * 1000 });
        return await handle.jsonValue();
    } catch (error) {
        signal.throwIfAborted();
        if (error.name === "TimeoutError") throw new Error("Вход в ФНС не завершился за 10 минут");
        if (!browser.isConnected()) throw new Error("Окно входа закрыто до завершения авторизации");
        throw error;
    } finally {
        signal.removeEventListener("abort", close);
        await close();
    }
}

function accountId(token) {
    try {
        const payload = JSON.parse(Buffer.from(token.split(".")[1], "base64url").toString("utf8"));
        const subject = typeof payload.sub === "string" ? JSON.parse(payload.sub) : payload.sub;
        if (typeof subject.id === "number" || typeof subject.id === "string" && subject.id) return String(subject.id);
    } catch {
        // The archive needs a stable account ID to prevent mixing accounts.
    }
    throw new Error("Не удалось определить идентификатор аккаунта ФНС");
}

export function createApi(session, endpoint = origin, delay) {
    const request = createTransport({ endpoint, delay, extraHeaders: {
        "User-Agent": session.deviceInfo.metaDetails.userAgent,
        "Origin": endpoint,
        "Referer": endpoint + "/",
    } });
    let { token, refreshToken } = session;
    return async (path, signal, options) => {
        try {
            return await request(path, signal, { ...options, token });
        } catch (error) {
            if (!(error instanceof HttpError) || error.status !== 401 || !refreshToken) throw error;
            const updated = await request("/api/v1/auth/token", signal, {
                body: { refreshToken, deviceInfo: session.deviceInfo },
            });
            if (typeof updated?.token !== "string" || !updated.token) throw new Error("ФНС не обновила токен входа");
            token = updated.token;
            refreshToken = updated.refreshToken || refreshToken;
            return request(path, signal, { ...options, token });
        }
    };
}

export function openArchive(directory, userId) {
    mkdirSync(directory, { recursive: true, mode: 0o700 });
    const db = new DatabaseSync(resolve(directory, "receipts.sqlite"));
    function transaction(action) {
        db.exec("BEGIN EXCLUSIVE");
        try {
            const result = action();
            db.exec("COMMIT");
            return result;
        } catch (error) {
            db.exec("ROLLBACK");
            throw error;
        }
    }
    try {
        db.exec("PRAGMA locking_mode = EXCLUSIVE");
        transaction(() => {
            db.exec(`
                CREATE TABLE IF NOT EXISTS settings (name TEXT PRIMARY KEY, value TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS records (
                    bucket TEXT NOT NULL,
                    id TEXT NOT NULL,
                    value TEXT NOT NULL,
                    PRIMARY KEY (bucket, id)
                );
            `);
            const saved = db.prepare("SELECT value FROM settings WHERE name = 'account'").get();
            if (saved && saved.value !== userId) {
                throw new Error("Этот архив принадлежит другому аккаунту ФНС. Укажите другую папку через --archive");
            }
            db.prepare("INSERT OR IGNORE INTO settings VALUES ('account', ?)").run(userId);
        });
        const get = db.prepare("SELECT value FROM records WHERE bucket = ? AND id = ?");
        const list = db.prepare("SELECT id FROM records WHERE bucket = ?");
        const upsert = db.prepare("INSERT OR REPLACE INTO records VALUES (?, ?, ?)");
        const drop = db.prepare("DELETE FROM records WHERE bucket = ? AND id = ?");
        const entries = db.prepare("SELECT id, value FROM records WHERE bucket = ?");
        return {
            read(store, key) {
                const row = get.get(store, String(key));
                return row && JSON.parse(row.value);
            },
            keys(store) {
                const ids = list.all(store).map(row => row.id);
                return store.endsWith("PageMetadata") ? ids.map(Number) : ids;
            },
            write(rows, deletes = []) {
                transaction(() => {
                    for (const [store, key, value] of rows) upsert.run(store, String(key), JSON.stringify(value));
                    for (const [store, key] of deletes) drop.run(store, String(key));
                });
            },
            save() {
                const data = { version: 1, exportedAt: new Date().toISOString() };
                for (const store of stores) {
                    data[store] = Object.fromEntries(entries.all(store).map(row => [row.id, JSON.parse(row.value)]));
                }
                const target = resolve(directory, "receipts.json");
                const temporary = resolve(directory, `.receipts-${randomUUID()}.tmp`);
                try {
                    writeFileSync(temporary, JSON.stringify(data) + "\n", { mode: 0o600, flag: "wx" });
                    renameSync(temporary, target);
                } finally {
                    rmSync(temporary, { force: true });
                }
                return target;
            },
            close: () => db.close(),
        };
    } catch (error) {
        db.close();
        if (error.errcode === 5) throw new Error("Этот архив уже открыт другой утилитой");
        throw error;
    }
}

async function main() {
    const { values } = parseArgs({ options: {
        archive: { type: "string", default: "./mco-archive" },
        "refresh-details": { type: "boolean" },
        help: { type: "boolean", short: "h" },
    } });
    if (values.help) {
        console.log("mco-export [--archive ПАПКА] [--refresh-details]");
        console.log("По умолчанию архив и JSON сохраняются в ./mco-archive");
        return;
    }

    process.umask(0o077);
    const controller = new AbortController();
    const stop = () => controller.abort();
    process.once("SIGINT", stop);
    process.once("SIGTERM", stop);
    const { signal } = controller;
    try {
        console.log("Войдите по номеру телефона в открывшемся окне ФНС");
        const session = await signIn(signal);
        const archive = openArchive(resolve(values.archive), accountId(session.token));
        try {
            let stage;
            let warnings = 0;
            let listed;
            let lastCount = 0;
            const result = await synchronize(archive, createApi(session), {
                signal,
                refreshDetails: values["refresh-details"],
                report(progress) {
                    if (stage !== progress.stage) {
                        stage = progress.stage;
                        console.log(stage);
                    }
                    if (stage === "список чеков" && progress.receipts !== undefined && progress.receipts !== listed) {
                        listed = progress.receipts;
                        const total = progress.receiptTotal === undefined ? "" : ` из ${progress.receiptTotal}`;
                        console.log(`Загружено записей списка — ${listed}${total}`);
                    }
                    for (const error of (progress.accountErrors ?? []).slice(warnings)) console.warn(error);
                    warnings = progress.accountErrors?.length ?? 0;
                    const count = (progress.details ?? 0) + (progress.unavailable ?? 0);
                    if (count && count % 10 === 0 && count !== lastCount) {
                        lastCount = count;
                        console.log(`Обработано чеков ${count} из ${progress.receipts}`);
                    }
                },
            });
            console.log(`Чеков ${result.receipts}, с детализацией ${result.details}, недоступных ${result.unavailable}`);
            if (result.unavailable || result.accountErrors.length) process.exitCode = 2;
        } finally {
            try {
                console.log(`JSON сохранён в ${archive.save()}`);
            } finally {
                archive.close();
            }
        }
    } finally {
        process.off("SIGINT", stop);
        process.off("SIGTERM", stop);
    }
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) {
    main().catch(error => {
        console.error(error.name === "AbortError" ? "Синхронизация остановлена" : error.message);
        process.exitCode = error.name === "AbortError" ? 130 : 1;
    });
}
