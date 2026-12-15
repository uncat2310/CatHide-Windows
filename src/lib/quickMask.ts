import { invoke } from "@tauri-apps/api/core";
import { quickBoxes, type Detection } from "./sensitive";

// Short-lived local worker. No clipboard access, image transfer, logging or translation requests.
async function run() {
  const found = await invoke<Detection>("quick_read");
  const boxes = quickBoxes(found);
  const partial = !!found.enhanced_error || (!found.language && !found.lines.length);
  await invoke("quick_result", { boxes, partial });
}

void run().catch(() => invoke("quick_result", { boxes: null, partial: true }).catch(() => {}));
