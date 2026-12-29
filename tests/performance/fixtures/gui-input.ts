/** The interior 16 by 16 pixels exclude the focus outline. */
export const inputBox = { x: 256, y: 64, width: 28, height: 28 };

// A press every seven frames plus one sixteenth of a frame sweeps the
// arrival phase at 60 Hz. Arm release with the press, independent of replies.
export const clickSchedule = {
  periodMs: ((7 + 1 / 16) * 1000) / 60,
  holdMs: 35,
};
