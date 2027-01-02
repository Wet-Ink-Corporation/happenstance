// `OriginStorage` in a real browser (#764): the file system that the suites,
// which run in Node over memory, cannot reach.
//
// Each test has a browser context of its own, so it starts with empty storage.
// A page is closed and not reloaded, so nothing of the first page is left but
// its files.

import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { after, before, test } from 'node:test';
import { setTimeout as sleep } from 'node:timers/promises';

import { chromium } from 'playwright-core';

const FILES = {
  '/': ['text/html', null],
  '/worker.js': ['text/javascript', 'worker.js'],
  '/page/origin_storage.js': ['text/javascript', 'build/page/origin_storage.js'],
  '/page/origin_storage_bg.wasm': ['application/wasm', 'build/page/origin_storage_bg.wasm'],
};

let browser;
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
  // Set CHROMIUM to use a browser that is already on the machine.
  browser = await chromium.launch({ executablePath: process.env.CHROMIUM || undefined });
  console.log(`Chromium ${browser.version()}`);
});

after(async () => {
  await browser?.close();
  server?.close();
});

/** A context with empty storage, closed when the test ends. */
async function site(t) {
  const context = await browser.newContext();
  t.after(() => context.close());
  return context;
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

test('a log and its read model outlive their page', { timeout: 60_000 }, async (t) => {
  const context = await site(t);
  let page = await open(context);
  await call(page, 'append', 2);
  await call(page, 'append', 1);
  assert.equal(await call(page, 'project'), 3);
  const written = await call(page, 'log');
  assert.equal(written.length, 3);

  page = await reopen(context, page);
  assert.deepEqual(await call(page, 'log'), written);
  assert.equal(await call(page, 'sold'), 3);

  // The checkpoint was kept too: the projection counts the new event alone.
  await call(page, 'append', 1);
  assert.equal(await call(page, 'project'), 1);
  assert.equal(await call(page, 'sold'), 4);
});

test('a second opener is refused until the first has gone', { timeout: 60_000 }, async (t) => {
  const context = await site(t);
  const first = await open(context);
  await call(first, 'append', 1);

  const second = await open(context);
  await assert.rejects(call(second, 'take'), /^Error: InUse\(/);
  await assert.rejects(call(second, 'log'), /^Error: InUse\(/);
  assert.equal((await call(first, 'log')).length, 1, 'the first is not disturbed');

  await first.close();
  await takeWhenFree(second);
  assert.equal((await call(second, 'log')).length, 1);
});

test('a sync goes on from its kept watermark', { timeout: 60_000 }, async (t) => {
  const context = await site(t);
  let page = await open(context);
  await call(page, 'append', 2);
  await call(page, 'append', 1);
  assert.equal(await call(page, 'unsynced'), undefined, 'no watermark yet');
  assert.equal(await call(page, 'sync'), 3);
  assert.deepEqual(await call(page, 'hub'), await call(page, 'log'));

  page = await reopen(context, page);
  // Asked of the watermark as well as of the sync. An edge that lost it pulls the
  // hub's log again, finds its own events there, and sends no more than this one.
  assert.equal(await call(page, 'unsynced'), 0, 'the watermark was kept');
  assert.equal(await call(page, 'sync'), 0, 'nothing is new');
  await call(page, 'append', 1);
  assert.equal(await call(page, 'unsynced'), 1);
  assert.equal(await call(page, 'sync'), 1, 'only what is new');
  const synced = await call(page, 'log');
  assert.equal(synced.length, 4);
  assert.deepEqual(await call(page, 'hub'), synced);
});
