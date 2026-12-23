/** On macOS the sign-in is kept in a private file instead of the keychain (see src-tauri/src/secrets.rs). */
export const isMac = (): boolean => navigator.userAgent.includes('Macintosh');
