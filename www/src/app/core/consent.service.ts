import { DOCUMENT, isPlatformBrowser } from '@angular/common';
import { DestroyRef, inject, Injectable, PLATFORM_ID, signal } from '@angular/core';

import { CONSENT_COOKIE_DOMAIN, CONSENT_COOKIE_NAME, CONSENT_STORAGE_KEY } from './chat.constants';

export type ConsentChoice = 'accepted' | 'rejected';

type AnalyticsStorage = 'granted' | 'denied';

/**
 * Light non-essential cookie consent (analytics / similar).
 * Essential site + chat storage are described in Privacy; this gate is for optional trackers.
 */
@Injectable({ providedIn: 'root' })
export class ConsentService {
  private readonly platformId = inject(PLATFORM_ID);
  private readonly doc = inject(DOCUMENT);
  private readonly destroyRef = inject(DestroyRef);
  private watching = false;

  /**
   * Re-read the shared cookie when the tab becomes active again (focus, pageshow,
   * visibilitychange), so a choice made on another subdomain applies without a reload.
   */
  watchSharedCookie(): void {
    if (this.watching || !isPlatformBrowser(this.platformId)) {
      return;
    }
    const view = this.doc.defaultView;
    if (!view) {
      return;
    }
    this.watching = true;
    const sync = (): void => this.hydrate();
    const syncIfVisible = (): void => {
      if (this.doc.visibilityState === 'visible') {
        this.hydrate();
      }
    };
    view.addEventListener('focus', sync);
    view.addEventListener('pageshow', sync);
    this.doc.addEventListener('visibilitychange', syncIfVisible);
    this.destroyRef.onDestroy(() => {
      view.removeEventListener('focus', sync);
      view.removeEventListener('pageshow', sync);
      this.doc.removeEventListener('visibilitychange', syncIfVisible);
    });
  }

  /** `null` = not decided yet (show banner). */
  readonly choice = signal<ConsentChoice | null>(null);

  /** Read any stored decision (browser only). The shared cookie wins over localStorage. */
  hydrate(): void {
    if (!isPlatformBrowser(this.platformId)) {
      return;
    }
    const cookie = this.readCookie();
    if (cookie === 'granted' || cookie === 'denied') {
      this.applyChoice(cookie === 'granted' ? 'accepted' : 'rejected', cookie);
      return;
    }
    try {
      const raw = localStorage.getItem(CONSENT_STORAGE_KEY);
      if (raw === 'accepted' || raw === 'rejected') {
        this.applyChoice(raw, raw === 'accepted' ? 'granted' : 'denied');
        this.writeCookie(raw === 'accepted' ? 'granted' : 'denied');
      }
    } catch {
      /* private mode */
    }
  }

  /** True when the visitor has not chosen yet. */
  pending(): boolean {
    return this.choice() === null;
  }

  /** True when non-essential cookies (e.g. GA) may run. */
  acceptsNonEssential(): boolean {
    return this.choice() === 'accepted';
  }

  accept(): void {
    this.persist('accepted');
  }

  reject(): void {
    this.persist('rejected');
  }

  private persist(value: ConsentChoice): void {
    this.choice.set(value);
    if (!isPlatformBrowser(this.platformId)) {
      return;
    }
    this.storeChoice(value);
    this.writeCookie(value === 'accepted' ? 'granted' : 'denied');
  }

  private applyChoice(choice: ConsentChoice, analyticsStorage: AnalyticsStorage): void {
    const changed = this.choice() !== choice;
    this.choice.set(choice);
    this.storeChoice(choice);
    if (changed) {
      this.updateGtag(analyticsStorage);
    }
  }

  private storeChoice(value: ConsentChoice): void {
    try {
      localStorage.setItem(CONSENT_STORAGE_KEY, value);
    } catch {
      /* private mode */
    }
  }

  private readCookie(): AnalyticsStorage | '' {
    const parts = document.cookie.split(';');
    let value: AnalyticsStorage | '' = '';
    for (const part of parts) {
      const trimmed = part.trim();
      if (!trimmed.startsWith(`${CONSENT_COOKIE_NAME}=`)) {
        continue;
      }
      const candidate = trimmed.slice(CONSENT_COOKIE_NAME.length + 1);
      if (candidate === 'granted' || candidate === 'denied') {
        value = candidate;
      }
    }
    return value;
  }

  private writeCookie(value: AnalyticsStorage): void {
    document.cookie = `${CONSENT_COOKIE_NAME}=; Path=/; Max-Age=0`;
    document.cookie = `${CONSENT_COOKIE_NAME}=${value}; Domain=${CONSENT_COOKIE_DOMAIN}; Path=/; Max-Age=31536000; SameSite=Lax; Secure`;
  }

  private updateGtag(analyticsStorage: AnalyticsStorage): void {
    const gtag = (
      globalThis as typeof globalThis & {
        gtag?: (...args: unknown[]) => void;
      }
    ).gtag;
    if (typeof gtag !== 'function') {
      return;
    }
    gtag('consent', 'update', { analytics_storage: analyticsStorage });
  }
}
