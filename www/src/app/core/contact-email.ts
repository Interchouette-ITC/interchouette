/** Base64 payload for the public contact address; decode with {@link decodeContactEmail}. */
export const CONTACT_EMAIL_B64 = 'Y29udGFjdEBpbnRlcmNob3VldHRlLm5ldA==';

/** Decode the public contact address at runtime. */
export function decodeContactEmail(): string {
  return atob(CONTACT_EMAIL_B64);
}

/** `mailto:` href for the public contact address. */
export function contactMailtoHref(): string {
  return `mailto:${decodeContactEmail()}`;
}
