import { DOCUMENT, isPlatformBrowser } from '@angular/common';
import { inject, Injectable, PLATFORM_ID } from '@angular/core';
import { NavigationEnd, Router } from '@angular/router';
import { filter } from 'rxjs/operators';

import {
  classifyTrackedHref,
  GA_CONSENT_DENIED,
  GA_MEASUREMENT_ID,
  isGaProductionHost,
} from './analytics.constants';
import { ConsentService } from './consent.service';

declare global {
  interface Window {
    dataLayer: unknown[];
    gtag?: (...args: unknown[]) => void;
  }
}

const GTAG_SRC = `https://www.googletagmanager.com/gtag/js?id=${GA_MEASUREMENT_ID}`;

@Injectable({ providedIn: 'root' })
export class AnalyticsService {
  private readonly platformId = inject(PLATFORM_ID);
  private readonly router = inject(Router);
  private readonly consent = inject(ConsentService);
  private readonly doc = inject(DOCUMENT);
  private booted = false;

  /**
   * Browser + production hosts only. Loads gtag with Consent Mode v2 defaults,
   * then applies any stored Accept / Decline choice.
   */
  init(): void {
    if (!isPlatformBrowser(this.platformId)) {
      return;
    }
    if (!isGaProductionHost(this.locationHostname())) {
      return;
    }
    this.consent.hydrate();
    this.boot();
    this.applySavedConsent();
  }

  /** Grant analytics storage after the visitor accepts non-essential cookies. */
  grantAnalytics(): void {
    this.updateConsent('granted');
  }

  /** Keep analytics storage denied after the visitor declines. */
  denyAnalytics(): void {
    this.updateConsent('denied');
  }

  /** Lead capture from the chat email form. */
  trackGenerateLead(): void {
    this.sendEvent('generate_lead', { method: 'chat_email' });
  }

  private boot(): void {
    if (this.booted) {
      return;
    }
    this.booted = true;

    const hadTag = typeof window.gtag === 'function';
    this.installStub();
    if (!hadTag) {
      window.gtag?.('consent', 'default', { ...GA_CONSENT_DENIED });
    }
    this.ensureScript();
    if (!hadTag) {
      window.gtag?.('js', new Date());
      window.gtag?.('config', GA_MEASUREMENT_ID, {
        send_page_view: false,
      });
    }

    this.router.events
      .pipe(filter((event): event is NavigationEnd => event instanceof NavigationEnd))
      .subscribe((event) => {
        this.sendPageView(event.urlAfterRedirects);
      });

    this.doc.addEventListener('click', this.onDocumentClick, true);
  }

  private applySavedConsent(): void {
    if (this.consent.acceptsNonEssential()) {
      this.updateConsent('granted');
      return;
    }
    if (this.consent.choice() === 'rejected') {
      this.updateConsent('denied');
    }
  }

  private updateConsent(analyticsStorage: 'granted' | 'denied'): void {
    if (!this.booted || typeof window.gtag !== 'function') {
      return;
    }
    window.gtag('consent', 'update', { analytics_storage: analyticsStorage });
  }

  private sendPageView(path: string): void {
    queueMicrotask(() => {
      const view = this.doc.defaultView;
      this.sendEvent('page_view', {
        page_path: path,
        page_location: view?.location.href ?? '',
        page_title: this.doc.title,
      });
    });
  }

  private sendEvent(name: string, params: Record<string, string>): void {
    if (!this.booted || typeof window.gtag !== 'function') {
      return;
    }
    window.gtag('event', name, params);
  }

  private readonly onDocumentClick = (event: Event): void => {
    const target = event.target;
    if (!(target instanceof Element)) {
      return;
    }
    const anchor = target.closest('a');
    const href = anchor?.getAttribute('href');
    if (!href) {
      return;
    }
    const kind = classifyTrackedHref(href, this.locationHostname());
    if (!kind) {
      return;
    }
    this.sendEvent(kind, { link_url: href });
  };

  private installStub(): void {
    window.dataLayer = window.dataLayer ?? [];
    if (typeof window.gtag === 'function') {
      return;
    }
    window.gtag = function gtag() {
      window.dataLayer.push(arguments);
    };
  }

  private ensureScript(): void {
    if (this.doc.head.querySelector(`script[src="${GTAG_SRC}"]`)) {
      return;
    }
    const script = this.doc.createElement('script');
    script.async = true;
    script.src = GTAG_SRC;
    this.doc.head.appendChild(script);
  }

  private locationHostname(): string {
    return this.doc.defaultView?.location.hostname ?? '';
  }
}
