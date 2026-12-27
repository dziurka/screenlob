// SPDX-License-Identifier: GPL-3.0-only
// Compares versions, and reads what GitHub says about the newest one.

/** The page for people. Nothing outside of it is ever opened. */
export const PROJECT = 'https://github.com/dziurka/screenlob/';

/** @returns {?number[]} the numbers of "0.3" or "v0.3.1", or null */
function numbers(version) {
    const [, ...parts] = /^v?(\d+)\.(\d+)(?:\.(\d+))?$/.exec(version) ?? [];
    return parts.length ? parts.map(part => Number(part ?? 0)) : null;
}

/** False also when one of them is not a version. */
export function isNewer(version, than) {
    const [a, b] = [numbers(version), numbers(than)];
    if (!a || !b)
        return false;
    const index = a.findIndex((number, i) => number !== b[i]);
    return index >= 0 && a[index] > b[index];
}

/**
 * @param {string} text - what GitHub has answered
 * @returns {?{version: string, page: string}} null when there is no release
 *     that is meant for everybody
 */
export function parseRelease(text) {
    let release;
    try {
        release = JSON.parse(text);
    } catch {
        return null;
    }
    if (typeof release?.tag_name !== 'string' || !/^v\d+\.\d+\.\d+$/.test(release.tag_name) ||
        release.prerelease || release.draft)
        return null;
    const page = String(release.html_url ?? '');
    return {
        version: release.tag_name.slice(1),
        page: page.startsWith(PROJECT) ? page : `${PROJECT}releases/latest`,
    };
}
