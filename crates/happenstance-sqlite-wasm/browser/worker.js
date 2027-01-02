// The browser gives the files to a dedicated worker only, so the calls run here.
import init, * as calls from './page/origin_storage.js';

const ready = init();
onmessage = async ({ data: { name, args } }) => {
  try {
    await ready;
    postMessage({ value: await calls[name](...args) });
  } catch (error) {
    postMessage({ error: String(error) });
  }
};
