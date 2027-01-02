// `OriginStorage` in a real browser (#764): the file system that the suites,
// which run in Node over memory, cannot reach.
//
// Each test has a browser profile of its own, in a new directory, so it starts
// with empty storage. The profile is a persistent one: the kind Playwright gives
// by default is a private window, which keeps its files in memory. A page is
// closed and not reloaded, so nothing of the first page is left but its files.

import assert from 'node:assert/strict';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { after, before, test } from 'node:test';
import { setTimeout as sleep } from 'node:timers/promises';

import { chromium } from 'playwright-core';

const FILES = {
  '/': ['text/html', null],
  '/worker.js': ['text/javascript', 'worker.js'],
  '/page/origin_storage.js': ['text/javascript', 'build/page/origin_storage.js'],
  '/page/origin_storage_bg.wasm': ['application/wasm', 'build/page/origin_storage_bg.wasm'],
};

let server;
let url;

before(async () => {
  server = createServer(async (request, response) => {
    const file = FILES[request.url];
    if (!file) return response.writeHead(404).end();
    const [type, path] = file;
    try {
      const body = path ? await readFile(new URL(path, import.meta.url)) : '<!doctype html>';
      response.writeHead(200, { 'content-type': type }).end(body);
    } catch (error) {
      response.writeHead(500).end(String(error));
    }
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  url = `http://127.0.0.1:${server.address().port}/`;
});

after(() => server?.close());

/**
 * Runs `work` with a browser profile that is removed afterwards. `start` opens a
 * browser on it, and closes the one before, so the two share only the disk.
 */
async function withProfile(work) {
  // A short path, because Chromium puts a socket there and limits its length.
  const directory = await mkdtemp(join(tmpdir(), 'hs-'));
  let context;
  const start = async () => {
    await context?.close();
    context = await chromium.launchPersistentContext(directory, {
      // Set CHROMIUM to use a browser that is already on the machine.
      executablePath: process.env.CHROMIUM || undefined,
    });
    return context;
  };
  try {
    await work(start);
  } finally {
    await context?.close();
    await rm(directory, { recursive: true, force: true, maxRetries: 5 });
  }
}

/** A page whose one worker stays until the page is closed. */
async function open(context) {
  const page = await context.newPage();
  await page.goto(url);
  return page;
}

/** Calls one export of `origin_storage.rs` in the page's worker. */
async function call(page, name, ...args) {
  const answer = await page.evaluate(
    (message) =>
      new Promise((resolve) => {
        self.storage ??= new Worker('/worker.js', { type: 'module' });
        self.storage.onmessage = ({ data }) => resolve(data);
        self.storage.onerror = ({ message }) => resolve({ error: `the worker failed: ${message}` });
        self.storage.postMessage(message);
      }),
    { name, args },
  );
  if (answer.error !== undefined) throw new Error(answer.error);
  return answer.value;
}

/** Waits for a closed page's worker to let the storage go, which takes a moment. */
async function takeWhenFree(page) {
  for (let attempt = 0; attempt < 50; attempt += 1) {
    try {
      return await call(page, 'take');
    } catch (error) {
      if (!error.message.startsWith('InUse')) throw error;
      await sleep(100);
    }
  }
  throw new Error('the storage was still in use five seconds after its page closed');
}

/** Closes `page` and opens the site again. */
async function reopen(context, page) {
  await page.close();
  const next = await open(context);
  await takeWhenFree(next);
  return next;
}

test('a log and its read model outlive their page and their browser', { timeout: 60_000 }, () =>
  withProfile(async (start) => {
    const first = await start();
    let page = await open(first);
    await call(page, 'append', 2);
    await call(page, 'append', 1);
    assert.equal(await call(page, 'project'), 3);
    const written = await call(page, 'log');
    assert.equal(written.length, 3);

    page = await reopen(first, page);
    assert.deepEqual(await call(page, 'log'), written);
    assert.equal(await call(page, 'sold'), 3);

    // The checkpoint was kept too: the projection counts the new event alone.
    await call(page, 'append', 1);
    assert.equal(await call(page, 'project'), 1);
    assert.equal(await call(page, 'sold'), 4);

    page = await open(await start());
    assert.equal((await call(page, 'log')).length, 4, 'after the browser was closed');
    assert.equal(await call(page, 'sold'), 4);
  }));

test('a second opener is refused until the first has gone', { timeout: 60_000 }, () =>
  withProfile(async (start) => {
    const context = await start();
    const first = await open(context);
    await call(first, 'append', 1);

    const second = await open(context);
    await assert.rejects(call(second, 'take'), /^Error: InUse\(/);
    await assert.rejects(call(second, 'log'), /^Error: InUse\(/);
    assert.equal((await call(first, 'log')).length, 1, 'the first is not disturbed');

    await first.close();
    await takeWhenFree(second);
    assert.equal((await call(second, 'log')).length, 1);
  }));

test('a sync goes on from its kept watermark', { timeout: 60_000 }, () =>
  withProfile(async (start) => {
    const context = await start();
    let page = await open(context);
    for (let write = 0; write < 3; write += 1) await call(page, 'append', 1);
    assert.equal(await call(page, 'unsynced'), undefined, 'no watermark yet');
    assert.equal(await call(page, 'sync'), 3);
    assert.deepEqual(await call(page, 'hub'), await call(page, 'log'));

    // The hub takes and gives two events at a time. A sync that began at the start
    // would offer the third again before it had pulled it and seen it there.
    page = await reopen(context, page);
    assert.equal(await call(page, 'unsynced'), 0, 'the watermark was kept');
    assert.equal(await call(page, 'sync'), 0, 'nothing is new');
    await call(page, 'append', 1);
    assert.equal(await call(page, 'unsynced'), 1);
    assert.equal(await call(page, 'sync'), 1, 'only what is new');
    const synced = await call(page, 'log');
    assert.equal(synced.length, 4);
    assert.deepEqual(await call(page, 'hub'), synced);
  }));
