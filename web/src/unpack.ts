// Unpacks what the hub sends, see crates/hub/src/squeeze.rs. On a slow line this is what keeps terminals fluent.

export const BROWSER = "deskroost.deflate.1";
let broken = false;
export function canUnpack(): boolean {
  if (broken) return false;
  try {
    new DecompressionStream("deflate-raw");
    return true;
  } catch {
    return false;
  }
}

const HEAD = 5;
/** One stream for the whole connection. Inside, every message has its kind and length in front. */
export class Unpacker {
  private readonly writer: WritableStreamDefaultWriter<BufferSource>;
  private parts: Uint8Array[] = [];
  private held = 0;
  private wanted = HEAD;
  private kind: number | null = null;

  constructor(
    private readonly give: (message: string | ArrayBuffer) => void,
    /** The connection is of no use any more. The next one is made without packing. */
    private readonly fail: () => void,
  ) {
    const stream = new DecompressionStream("deflate-raw");
    this.writer = stream.writable.getWriter();
    void this.read(stream.readable.getReader() as ReadableStreamDefaultReader<Uint8Array>);
  }

  add(packed: ArrayBuffer) {
    // A failure shows in `read` as well.
    this.writer.write(new Uint8Array(packed)).catch(() => {});
  }

  private async read(from: ReadableStreamDefaultReader<Uint8Array>) {
    try {
      for (;;) {
        const { value, done } = await from.read();
        if (done) break;
        this.parts.push(value);
        this.held += value.length;
        while (this.held >= this.wanted) this.next();
      }
    } catch (e) {
      console.error("unpacking failed", e);
      broken = true;
      this.fail();
    }
  }

  private next() {
    const data = this.take(this.wanted);
    if (this.kind === null) {
      this.kind = data[0] ?? 0;
      this.wanted = new DataView(data.buffer).getUint32(1);
      if (this.wanted) return;
    }
    const body = this.wanted ? data : new Uint8Array();
    const kind = this.kind;
    this.kind = null;
    this.wanted = HEAD;
    this.give(kind === 0 ? new TextDecoder().decode(body) : body.buffer);
  }

  private take(n: number): Uint8Array<ArrayBuffer> {
    const out = new Uint8Array(n);
    let at = 0;
    while (at < n) {
      const first = this.parts[0];
      if (!first) break;
      const part = first.subarray(0, n - at);
      out.set(part, at);
      at += part.length;
      if (part.length === first.length) this.parts.shift();
      else this.parts[0] = first.subarray(part.length);
    }
    this.held -= n;
    return out;
  }
}
