/**
 * Running totals of commit work in the reconciler, which tests compare across a
 * commit: `described` counts each instance whose declaration a describe
 * visited, `compared` each component declaration whose fields a commit
 * compared with the acknowledged ones.
 */
export const commitCounters = { described: 0, compared: 0 };
