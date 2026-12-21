import type { GuiKitContract } from "../gui-kit/kit.js";
import { nativeControlLooks } from "../gui-kit/native-parts.js";
import { cybertronTokens } from "./tokens.js";

/** Cybertron's authored native-control appearance and motion, at a 16-unit em. */
export function cybertronLooks(
  contract: Pick<GuiKitContract, "guiPaintPartIndex">,
) {
  return nativeControlLooks(contract, cybertronTokens, {
    switchLabels: true,
    trackCut: 6,
    thumbCut: 5,
    thumbScale: 1,
    markerGlow: 0.6,
    markerRadius: 2,
  });
}
