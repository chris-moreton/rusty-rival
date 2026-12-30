// Rusty Rival in a web page (or Node): loads the WebAssembly module built
// from this crate and runs its text commands. No dependencies.
//
//   const engine = await loadRustyRival(await fetch("/rusty-rival.wasm"));
//   engine.command("strength 1200");
//   const { move } = engine.command("go 1000", START_FEN, ["e2e4"]);
//
// The module has one thread and a search blocks until it ends, so in a page
// keep it in a Web Worker. Licence: GPL-3.0-or-later, as the engine.

export const START_FEN = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";

/** An error answer from the engine: `kind` is fen, move, argument, busy or internal. */
export class EngineError extends Error {
  constructor(kind, message) {
    super(message);
    this.name = "EngineError";
    this.kind = kind;
  }
}

// The few WASI calls Rust's standard library makes: clocks, random bytes for
// hash seeds, an empty environment, and stderr for a panic message.
function wasi(getMemory, onStderr) {
  const view = () => new DataView(getMemory().buffer);
  const decoder = new TextDecoder();
  return {
    clock_time_get(id, _precision, out) {
      const ms = id === 0 ? Date.now() : performance.now();
      view().setBigUint64(out, BigInt(Math.round(ms * 1e6)), true);
      return 0;
    },
    random_get(pointer, length) {
      const bytes = new Uint8Array(getMemory().buffer, pointer, length);
      // getRandomValues takes at most 65,536 bytes a call.
      for (let i = 0; i < length; i += 65536) crypto.getRandomValues(bytes.subarray(i, Math.min(length, i + 65536)));
      return 0;
    },
    environ_sizes_get(countOut, sizeOut) {
      view().setUint32(countOut, 0, true);
      view().setUint32(sizeOut, 0, true);
      return 0;
    },
    environ_get() {
      return 0;
    },
    fd_write(_fd, iovs, iovsLength, writtenOut) {
      const v = view();
      let written = 0;
      let text = "";
      for (let i = 0; i < iovsLength; i++) {
        const pointer = v.getUint32(iovs + i * 8, true);
        const length = v.getUint32(iovs + i * 8 + 4, true);
        text += decoder.decode(new Uint8Array(getMemory().buffer, pointer, length), { stream: true });
        written += length;
      }
      if (text) onStderr(text);
      v.setUint32(writtenOut, written, true);
      return 0;
    },
    proc_exit(code) {
      throw new Error(`the engine module exited (${code})`);
    },
  };
}

/**
 * Loads the engine. `source` is the module's bytes (ArrayBuffer or typed
 * array), a Response or a promise of one, or a compiled WebAssembly.Module.
 */
export async function loadRustyRival(source, { onStderr = (text) => console.error(text) } = {}) {
  let memory = null;
  const imports = { wasi_snapshot_preview1: wasi(() => memory, onStderr) };
  source = await source;
  let instance;
  if (source instanceof WebAssembly.Module) {
    instance = await WebAssembly.instantiate(source, imports);
  } else if (typeof Response !== "undefined" && source instanceof Response) {
    // Not instantiateStreaming: it needs the application/wasm content type,
    // and a host that serves another one would fail for no good reason.
    instance = (await WebAssembly.instantiate(await source.arrayBuffer(), imports)).instance;
  } else {
    instance = (await WebAssembly.instantiate(source, imports)).instance;
  }
  const { rr_alloc, rr_free, rr_command } = instance.exports;
  memory = instance.exports.memory;
  const encoder = new TextEncoder();
  const decoder = new TextDecoder();

  /** Runs one raw command text and returns the raw answer text. */
  function raw(text) {
    const bytes = encoder.encode(text);
    const pointer = rr_alloc(bytes.length);
    let answer;
    try {
      new Uint8Array(memory.buffer, pointer, bytes.length).set(bytes);
      answer = rr_command(pointer, bytes.length);
    } finally {
      rr_free(pointer, bytes.length);
    }
    const length = new DataView(memory.buffer).getUint32(answer, true);
    return decoder.decode(new Uint8Array(memory.buffer, answer + 4, length));
  }

  /**
   * Runs a command and returns its `key=value` answer as an object of
   * strings; throws EngineError on an error answer. `fen` and `moves` (an
   * array of UCI moves) are for the commands about a position.
   */
  function command(head, fen, moves) {
    const text = fen === undefined ? head : `${head}\n${fen}\n${(moves ?? []).join(" ")}`;
    const lines = raw(text).split("\n");
    if (lines[0] !== "ok") {
      const match = /^error (\w+): (.*)$/.exec(lines[0]);
      throw new EngineError(match ? match[1] : "internal", match ? match[2] : lines[0]);
    }
    const values = {};
    for (const line of lines.slice(1)) {
      const at = line.indexOf("=");
      values[line.slice(0, at)] = line.slice(at + 1);
    }
    return values;
  }

  return { command, raw };
}
