// A document open in a small pool of workers.

const WORKERS = Math.max(1, Math.min(4, (navigator.hardwareConcurrency || 2) - 1));

export class Engine {
  #workers = [];
  #idle = [];
  onidle = () => {};

  // Rejects with a readable message if the file cannot be opened.
  static async open(blob) {
    const engine = new Engine();
    try {
      const { sizes } = await engine.#start(blob);
      engine.sizes = sizes;
    } catch (e) {
      engine.close();
      throw e;
    }
    for (let i = 1; i < WORKERS; i++) engine.#start(blob).catch(() => {});
    return engine;
  }

  async #start(blob) {
    const worker = new Worker("worker.js");
    this.#workers.push(worker);
    const result = await this.#send(worker, { type: "open", blob });
    this.#idle.push(worker);
    this.onidle();
    return result;
  }

  #send(worker, message) {
    return new Promise((resolve, reject) => {
      worker.onmessage = ({ data }) => (data.error === undefined ? resolve(data.result) : reject(new Error(data.error)));
      worker.onerror = (e) => reject(new Error(e.message || "The worker failed to start"));
      worker.postMessage(message);
    });
  }

  get hasIdle() {
    return this.#idle.length > 0;
  }

  // Only call when hasIdle.
  async run(message) {
    const worker = this.#idle.pop();
    try {
      return await this.#send(worker, message);
    } finally {
      this.#idle.push(worker);
      queueMicrotask(() => this.onidle());
    }
  }

  close() {
    for (const worker of this.#workers) worker.terminate();
    this.onidle = () => {};
  }
}
