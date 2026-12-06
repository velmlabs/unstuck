// NUL-delimited JSON transport for Chrome's --remote-debugging-pipe (fds 3/4).
import type { Readable, Writable } from 'node:stream';

export class PipeCdp {
  private buf: Buffer = Buffer.alloc(0);
  private readonly messageHandlers = new Set<(msg: any) => void>();
  private readonly closeHandlers = new Set<() => void>();
  private closed = false;

  constructor(
    private readonly writeStream: Writable,
    private readonly readStream: Readable,
  ) {
    this.readStream.on('data', (chunk: Buffer | string) => {
      const b = typeof chunk === 'string' ? Buffer.from(chunk, 'utf8') : chunk;
      this.buf = this.buf.length === 0 ? b : Buffer.concat([this.buf, b]);
      let idx: number;
      while ((idx = this.buf.indexOf(0)) !== -1) {
        const frame = this.buf.subarray(0, idx);
        this.buf = this.buf.subarray(idx + 1);
        if (frame.length === 0) continue;
        let parsed: unknown;
        try {
          parsed = JSON.parse(frame.toString('utf8'));
        } catch {
          continue;
        }
        for (const h of [...this.messageHandlers]) h(parsed);
      }
    });

    const handleClose = () => {
      if (this.closed) return;
      this.closed = true;
      for (const h of [...this.closeHandlers]) h();
    };

    this.readStream.once('end', handleClose);
    this.readStream.once('close', handleClose);
    this.readStream.once('error', handleClose);
    this.writeStream.once('close', handleClose);
    this.writeStream.once('error', handleClose);
  }

  send(msg: object): void {
    if (this.closed || this.writeStream.destroyed) {
      throw new Error('PipeCdp is closed');
    }
    this.writeStream.write(`${JSON.stringify(msg)}\0`);
  }

  onMessage(h: (msg: any) => void): () => void {
    this.messageHandlers.add(h);
    return () => {
      this.messageHandlers.delete(h);
    };
  }

  onClose(h: () => void): () => void {
    if (this.closed) {
      h();
      return () => {};
    }
    this.closeHandlers.add(h);
    return () => {
      this.closeHandlers.delete(h);
    };
  }
}
