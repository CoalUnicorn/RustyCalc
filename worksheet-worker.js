import init, { WorksheetRasterizer } from "./worksheet-rasterizer.js";

try {
    await init();
    const rasterizer = new WorksheetRasterizer();
    self.onmessage = ({ data }) => {
        try {
            const [attempt, bitmap] = rasterizer.draw(new Uint8Array(data));
            try {
                self.postMessage({ type: "frame", attempt, bitmap }, [bitmap]);
            } catch (error) {
                bitmap.close();
                throw error;
            }
        } catch (error) {
            self.postMessage({ type: "error", message: String(error) });
        }
    };
    self.postMessage({ type: "ready" });
} catch (error) {
    self.postMessage({ type: "error", message: String(error) });
}
