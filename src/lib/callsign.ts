/**
 * Letters, numbers and underscores. The first and last character is a letter
 * or a number, as RMAPI requires. No dashes: the TAK Server scripts break on them.
 */
export const CALLSIGN_PATTERN = /^[a-zA-Z0-9](?:[a-zA-Z0-9_]*[a-zA-Z0-9])?$/;
