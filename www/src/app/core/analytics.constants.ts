/**
 * Public GA4 measurement ID for interchouette.net
 * (property 348009161 / stream matched to live site tag).
 */
export const GA_MEASUREMENT_ID = 'G-TGZKWJK2D3';

/** Hostnames that may load the GA4 tag. */
export const GA_PRODUCTION_HOSTS = ['interchouette.net', 'www.interchouette.net'] as const;

export const GA_CONSENT_DENIED = {
  analytics_storage: 'denied',
  ad_storage: 'denied',
  ad_user_data: 'denied',
  ad_personalization: 'denied',
  wait_for_update: 500,
} as const;

/** True only on the production apex / www hosts that own this measurement ID. */
export function isGaProductionHost(hostname: string): boolean {
  return (GA_PRODUCTION_HOSTS as readonly string[]).includes(hostname);
}

export type TrackedClickEvent = 'contact_click' | 'outbound_itc_click';

/**
 * Map an anchor href to a GA event.
 * `mailto:`, LinkedIn, and GitHub count as contact; other first-party hosts as outbound.
 */
export function classifyTrackedHref(href: string, currentHost: string): TrackedClickEvent | null {
  const raw = href.trim();
  if (!raw) {
    return null;
  }
  if (raw.toLowerCase().startsWith('mailto:')) {
    return 'contact_click';
  }

  let url: URL;
  try {
    url = new URL(raw, `https://${currentHost || 'interchouette.net'}`);
  } catch {
    return null;
  }

  const host = url.hostname.toLowerCase();
  if (host === 'linkedin.com' || host.endsWith('.linkedin.com')) {
    return 'contact_click';
  }
  if (host === 'github.com' || host.endsWith('.github.com')) {
    return 'contact_click';
  }
  if (isOutboundItcHost(host, currentHost)) {
    return 'outbound_itc_click';
  }
  return null;
}

function isOutboundItcHost(host: string, currentHost: string): boolean {
  const current = currentHost.toLowerCase();
  if (host === current) {
    return false;
  }
  const apex = current === 'www.interchouette.net' ? 'interchouette.net' : current;
  if (host === apex || host === `www.${apex}`) {
    return false;
  }
  if (host === 'rust.contact' || host === 'www.rust.contact') {
    return true;
  }
  if (
    host === 'interchouette.nl' ||
    host === 'www.interchouette.nl' ||
    host === 'interchouette.fr' ||
    host === 'www.interchouette.fr'
  ) {
    return true;
  }
  return host.endsWith('.interchouette.net');
}
