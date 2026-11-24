const TIMEOUT_MS = 3000;

export class WorksheetPort {
    constructor(wake) {
        if (document.fonts.size > 0 || new URL(location.href).searchParams.get("worksheet-renderer") === "page") {
            this.state = "disabled";
            return;
        }
        this.wake = wake;
        this.state = "starting";
        this.worker = new Worker(new URL("worksheet-worker.js", document.baseURI), { type: "module" });
        this.worker.onmessage = ({ data }) => {
            if (data.type === "ready" && this.state === "starting") {
                this.state = "ready";
            } else if (data.type === "frame" && this.state === "busy") {
                this.reply = data;
                this.state = "ready";
            } else {
                data.bitmap?.close();
                this.fail();
                return;
            }
            clearTimeout(this.timeout);
            this.wake();
        };
        this.worker.onerror = () => this.fail();
        this.worker.onmessageerror = () => this.fail();
        this.armTimeout();
    }

    armTimeout() {
        this.timeout = setTimeout(() => this.fail(), TIMEOUT_MS);
    }

    fail() {
        const wake = this.wake;
        this.dispose();
        this.state = "failed";
        wake?.();
    }

    status() {
        return this.state;
    }

    send(bytes) {
        if (this.state !== "ready") throw new Error("Worksheet worker is not ready.");
        // Rust owns the input slice. Transfer a separate buffer to the worker.
        const buffer = bytes.slice().buffer;
        this.worker.postMessage(buffer, [buffer]);
        this.state = "busy";
        this.armTimeout();
    }

    takeReply() {
        const reply = this.reply;
        this.reply = undefined;
        return reply;
    }

    dispose() {
        this.state = "disabled";
        this.wake = undefined;
        clearTimeout(this.timeout);
        this.reply?.bitmap.close();
        this.reply = undefined;
        if (this.worker) {
            this.worker.onmessage = null;
            this.worker.onerror = null;
            this.worker.onmessageerror = null;
            this.worker.terminate();
            this.worker = undefined;
        }
    }
}
