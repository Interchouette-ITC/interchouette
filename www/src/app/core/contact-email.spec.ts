import { CONTACT_EMAIL_B64, contactMailtoHref, decodeContactEmail } from './contact-email';

describe('contact email obfuscation', () => {
  it('stores a base64 payload and decodes it with atob', () => {
    expect(CONTACT_EMAIL_B64).not.toContain('@');
    expect(decodeContactEmail()).toBe(atob(CONTACT_EMAIL_B64));
    expect(decodeContactEmail()).toContain('@');
    expect(contactMailtoHref()).toBe(`mailto:${decodeContactEmail()}`);
  });
});
