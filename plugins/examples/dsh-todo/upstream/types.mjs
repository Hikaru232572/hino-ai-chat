// Adapted from dsh-todo by Dennis Rongo (MIT); see upstream/LICENSE.
/**
 * Shared todo vocabulary, imported by both halves.
 *
 * This module is deliberately dependency-free (no cordis, no react, no zod) so
 * the host half, the client half, and the smoke test can all import it without
 * dragging a runtime into the browser bundle.
 *
 * @module @dennisrongo/dsh-todo/types
 */
/** Every status, in board order — the order the UI presents and groups by. */
export const STATUSES = ['backlog', 'todo', 'in-progress', 'blocked', 'done'];
/** The status a task gets when none is supplied, and the fallback for junk input. */
export const DEFAULT_STATUS = 'todo';
/** Every priority, most urgent first. */
export const PRIORITIES = ['p0', 'p1', 'p2', 'p3'];
/** The priority a task gets when none is supplied. */
export const DEFAULT_PRIORITY = 'p2';
/** True when this status means the work is finished. */
export function isDoneStatus(status) {
    return status === 'done';
}
/** Coerce untrusted input to a known status, falling back to the default. */
export function toStatus(value) {
    return typeof value === 'string' && STATUSES.includes(value)
        ? value
        : DEFAULT_STATUS;
}
/** Coerce untrusted input to a known priority, falling back to the default. */
export function toPriority(value) {
    return typeof value === 'string' && PRIORITIES.includes(value)
        ? value
        : DEFAULT_PRIORITY;
}
/**
 * Normalize a release/sprint label: trimmed, collapsed, capped, and `undefined`
 * when empty — so an absent label is one value, never `''` competing with it.
 */
export function normalizeLabel(raw) {
    if (typeof raw !== 'string')
        return undefined;
    const text = raw.replace(/\s+/g, ' ').trim().slice(0, MAX_LABEL);
    return text.length > 0 ? text : undefined;
}
/**
 * A release: one to three numeric segments, e.g. `1`, `1.5`, `0.5.1`. The
 * third segment is the patch level, so a fix shipping on top of 0.5 has a
 * label of its own instead of overloading the minor.
 */
const RELEASE_LABEL_RE = /^\d+(\.\d+){0,2}$/;
/**
 * A sprint: a single decimal, e.g. `1`, `1.5`, `24`. A sprint is a point on a
 * calendar, not a shipped artefact, so it takes no patch segment.
 */
const SPRINT_LABEL_RE = /^\d+(\.\d+)?$/;
/**
 * Coerce untrusted input to a valid label for `field`, or `undefined`.
 *
 * Both fields stay purely numeric — `v1.5` and `Sprint 24` never pass — so
 * labels sort without mixing alpha and numeric; they differ only in how many
 * segments are allowed. Callers refuse on `undefined` rather than dropping the
 * input, the same contract as {@link normalizeDueDate}.
 */
export function normalizeVersionLabel(raw, field) {
    const label = normalizeLabel(raw);
    if (label === undefined)
        return undefined;
    const pattern = field === 'release' ? RELEASE_LABEL_RE : SPRINT_LABEL_RE;
    return pattern.test(label) ? label : undefined;
}
/**
 * Compare two numeric labels SEGMENT BY SEGMENT, newest first.
 *
 * Version semantics, not decimal: `1.10` outranks `1.9`, and `0.5.1` sits
 * between `0.5` and `0.6`. A label that is not numeric at all (data written
 * before the rule existed) falls back to a numeric-aware string compare, so
 * legacy lists still group in a sane order.
 */
export function compareVersionsDesc(a, b) {
    const segsA = a.split('.');
    const segsB = b.split('.');
    const numeric = (segs) => segs.every((s) => s.length > 0 && /^\d+$/.test(s));
    if (!numeric(segsA) || !numeric(segsB))
        return b.localeCompare(a, undefined, { numeric: true });
    for (let i = 0; i < Math.max(segsA.length, segsB.length); i += 1) {
        // A missing segment is 0, so 0.5 ranks below 0.5.1 rather than equal to it.
        const diff = Number(segsB[i] ?? '0') - Number(segsA[i] ?? '0');
        if (diff !== 0)
            return diff;
    }
    return 0;
}
/** Matches a `YYYY-MM-DD` calendar date. */
const DATE_RE = /^\d{4}-\d{2}-\d{2}$/;
/**
 * Coerce untrusted input to a `YYYY-MM-DD` date, or `undefined`.
 *
 * The shape is checked AND the date is round-tripped through `Date`, so
 * `2025-02-31` is rejected rather than silently normalized to March 3rd by the
 * browser's date input.
 */
export function normalizeDueDate(raw) {
    if (typeof raw !== 'string')
        return undefined;
    const text = raw.trim();
    if (!DATE_RE.test(text))
        return undefined;
    // Parsed as UTC so the check cannot drift a day either side of the date line.
    const parsed = new Date(`${text}T00:00:00Z`);
    if (Number.isNaN(parsed.getTime()))
        return undefined;
    return parsed.toISOString().slice(0, 10) === text ? text : undefined;
}
/** Hard cap on stored title length; enforced on both sides. */
export const MAX_TEXT = 500;
/**
 * Hard cap on stored description length. Much larger than {@link MAX_TEXT}
 * because a description holds acceptance criteria and repro steps; reusing the
 * title's 500 would silently truncate real notes.
 */
export const MAX_DESC = 5000;
/** Hard cap on a release/sprint label, which is a tag rather than prose. */
export const MAX_LABEL = 60;
/** Hard cap on stored items per workspace, so a runaway client cannot bloat the file. */
export const MAX_ITEMS = 1000;
