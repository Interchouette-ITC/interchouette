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

  function setSharedCookie(value: 'granted' | 'denied'): void {
    document.cookie = `${CONSENT_COOKIE_NAME}=; Path=/; Max-Age=0`;
    document.cookie = `${CONSENT_COOKIE_NAME}=${value}; Path=/`;
  }

  function lastConsentUpdate(): unknown {
    return dataLayerCalls()
      .filter((call) => call[0] === 'consent' && call[1] === 'update')
      .at(-1)?.[2];
  }

  it('applies a withdrawal made elsewhere when the open tab regains focus', () => {
    setSharedCookie('granted');
    const consent = TestBed.inject(ConsentService);
    consent.hydrate();
    consent.watchSharedCookie();
    consent.watchSharedCookie();
    expect(consent.choice()).toBe('accepted');

    setSharedCookie('denied');
    window.dispatchEvent(new Event('focus'));

    expect(consent.choice()).toBe('rejected');
    expect(localStorage.getItem(CONSENT_STORAGE_KEY)).toBe('rejected');
    expect(lastConsentUpdate()).toEqual({ analytics_storage: 'denied' });
  });

  it('applies an acceptance made elsewhere on pageshow and when the tab becomes visible', () => {
    setSharedCookie('denied');
    const consent = TestBed.inject(ConsentService);
    consent.hydrate();
    consent.watchSharedCookie();
    expect(consent.choice()).toBe('rejected');

    setSharedCookie('granted');
    window.dispatchEvent(new Event('pageshow'));

    expect(consent.choice()).toBe('accepted');
    expect(lastConsentUpdate()).toEqual({ analytics_storage: 'granted' });

    setSharedCookie('denied');
    document.dispatchEvent(new Event('visibilitychange'));

    expect(consent.choice()).toBe('rejected');
    expect(lastConsentUpdate()).toEqual({ analytics_storage: 'denied' });
  });

  it('stops re-reading the shared cookie once the injector is destroyed', () => {
    setSharedCookie('granted');
    const consent = TestBed.inject(ConsentService);
    consent.hydrate();
    consent.watchSharedCookie();
    TestBed.resetTestingModule();

    setSharedCookie('denied');
    window.dispatchEvent(new Event('focus'));

    expect(consent.choice()).toBe('accepted');
  });

  it('does not send another gtag consent update when activation events find the same choice', () => {
    setSharedCookie('granted');
    const consent = TestBed.inject(ConsentService);
    consent.hydrate();
    consent.watchSharedCookie();
    const updatesBefore = dataLayerCalls().filter(
      (call) => call[0] === 'consent' && call[1] === 'update',
    ).length;
    expect(updatesBefore).toBe(1);

    window.dispatchEvent(new Event('focus'));
    window.dispatchEvent(new Event('focus'));
    window.dispatchEvent(new Event('pageshow'));
    document.dispatchEvent(new Event('visibilitychange'));

    const updatesAfter = dataLayerCalls().filter(
      (call) => call[0] === 'consent' && call[1] === 'update',
    ).length;
    expect(updatesAfter).toBe(updatesBefore);
    expect(consent.choice()).toBe('accepted');

    setSharedCookie('denied');
    window.dispatchEvent(new Event('focus'));

    expect(consent.choice()).toBe('rejected');
    expect(lastConsentUpdate()).toEqual({ analytics_storage: 'denied' });
    expect(
      dataLayerCalls().filter((call) => call[0] === 'consent' && call[1] === 'update').length,
    ).toBe(updatesBefore + 1);
  });
});
