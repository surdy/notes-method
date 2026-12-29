/**
 * The `id` of an element of the app. A note keeps its own ids, so that links to them work, and one that is the same would be
 * found before that of the app. So the end is another one each time that the app is opened.
 */
export const appId = (name: string) => `${name}-${END}`;

const END = crypto.getRandomValues(new Uint32Array(2)).join('-');
