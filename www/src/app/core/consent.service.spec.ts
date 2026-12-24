import { TestBed } from '@angular/core/testing';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import { CONSENT_COOKIE_NAME, CONSENT_STORAGE_KEY } from './chat.constants';
import { ConsentService } from './consent.service';

function dataLayerCalls(): unknown[][] {
  return (window.dataLayer ?? []).map((entry) => Array.from(entry as ArrayLike<unknown>));
}

describe('ConsentService', () => {
  const cookieDescriptor = Object.getOwnPropertyDescriptor(Document.prototype, 'cookie');

  beforeEach(() => {
    localStorage.removeItem(CONSENT_STORAGE_KEY);
    document.cookie = `${CONSENT_COOKIE_NAME}=; Path=/; Max-Age=0`;
    window.dataLayer = [];
    window.gtag = function gtag() {
      window.dataLayer.push(arguments);
    };
    TestBed.configureTestingModule({
      providers: [ConsentService],
    });
  });

  afterEach(() => {
    if (cookieDescriptor) {
      Object.defineProperty(document, 'cookie', cookieDescriptor);
    }
    localStorage.removeItem(CONSENT_STORAGE_KEY);
    document.cookie = `${CONSENT_COOKIE_NAME}=; Path=/; Max-Age=0`;
    delete (window as { gtag?: unknown }).gtag;
    delete (window as { dataLayer?: unknown }).dataLayer;
    TestBed.resetTestingModule();
  });

  it('hydrates granted cookie consent and updates gtag when localStorage is empty', () => {
    document.cookie = `${CONSENT_COOKIE_NAME}=granted; Path=/`;
    const consent = TestBed.inject(ConsentService);

    consent.hydrate();

    expect(consent.choice()).toBe('accepted');
    expect(localStorage.getItem(CONSENT_STORAGE_KEY)).toBe('accepted');
    const update = dataLayerCalls().find((call) => call[0] === 'consent' && call[1] === 'update');
    expect(update?.[2]).toEqual({ analytics_storage: 'granted' });
  });

  it('hydrates denied cookie consent and updates gtag when localStorage is empty', () => {
    document.cookie = `${CONSENT_COOKIE_NAME}=denied; Path=/`;
    const consent = TestBed.inject(ConsentService);

    consent.hydrate();

    expect(consent.choice()).toBe('rejected');
    expect(localStorage.getItem(CONSENT_STORAGE_KEY)).toBe('rejected');
    const update = dataLayerCalls().find((call) => call[0] === 'consent' && call[1] === 'update');
    expect(update?.[2]).toEqual({ analytics_storage: 'denied' });
  });

  it('writes the shared cookie when localStorage already has a choice', () => {
    localStorage.setItem(CONSENT_STORAGE_KEY, 'accepted');
    const writes: string[] = [];
    const descriptor = Object.getOwnPropertyDescriptor(Document.prototype, 'cookie');
    Object.defineProperty(document, 'cookie', {
      configurable: true,
      get() {
        return descriptor?.get?.call(document) ?? '';
      },
      set(value: string) {
        writes.push(value);
        descriptor?.set?.call(document, value);
      },
    });
    const consent = TestBed.inject(ConsentService);

    consent.hydrate();

    expect(consent.choice()).toBe('accepted');
    expect(writes.some((value) => value.includes(`${CONSENT_COOKIE_NAME}=granted`))).toBe(true);
    expect(writes.some((value) => value.includes('Domain=.interchouette.net'))).toBe(true);
  });

  it('lets a denied shared cookie override a stale localStorage acceptance', () => {
    localStorage.setItem(CONSENT_STORAGE_KEY, 'accepted');
    document.cookie = `${CONSENT_COOKIE_NAME}=denied; Path=/`;
    const consent = TestBed.inject(ConsentService);

    consent.hydrate();

    expect(consent.choice()).toBe('rejected');
    expect(localStorage.getItem(CONSENT_STORAGE_KEY)).toBe('rejected');
    const update = dataLayerCalls().find((call) => call[0] === 'consent' && call[1] === 'update');
    expect(update?.[2]).toEqual({ analytics_storage: 'denied' });
  });

  it('lets a granted shared cookie override a stale localStorage rejection', () => {
    localStorage.setItem(CONSENT_STORAGE_KEY, 'rejected');
    document.cookie = `${CONSENT_COOKIE_NAME}=granted; Path=/`;
    const consent = TestBed.inject(ConsentService);

    consent.hydrate();

    expect(consent.choice()).toBe('accepted');
    expect(localStorage.getItem(CONSENT_STORAGE_KEY)).toBe('accepted');
    const update = dataLayerCalls().find((call) => call[0] === 'consent' && call[1] === 'update');
    expect(update?.[2]).toEqual({ analytics_storage: 'granted' });
  });
});
