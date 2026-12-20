import { describe, expect, it } from 'vitest';

import { classifyTrackedHref, isGaProductionHost } from './analytics.constants';

describe('isGaProductionHost', () => {
  it('allows only the production apex and www hosts', () => {
    expect(isGaProductionHost('interchouette.net')).toBe(true);
    expect(isGaProductionHost('www.interchouette.net')).toBe(true);
    expect(isGaProductionHost('localhost')).toBe(false);
    expect(isGaProductionHost('127.0.0.1')).toBe(false);
    expect(isGaProductionHost('interchouette-static.onrender.com')).toBe(false);
    expect(isGaProductionHost('interchouette.fr')).toBe(false);
  });
});

describe('classifyTrackedHref', () => {
  it('maps mailto, LinkedIn, and GitHub to contact_click', () => {
    expect(classifyTrackedHref('mailto:contact@interchouette.net', 'interchouette.net')).toBe(
      'contact_click',
    );
    expect(
      classifyTrackedHref('https://www.linkedin.com/in/gregoryroussac/', 'interchouette.net'),
    ).toBe('contact_click');
    expect(classifyTrackedHref('https://github.com/Interchouette-ITC', 'interchouette.net')).toBe(
      'contact_click',
    );
  });

  it('maps other first-party hosts to outbound_itc_click', () => {
    expect(classifyTrackedHref('https://rust.contact/', 'interchouette.net')).toBe(
      'outbound_itc_click',
    );
    expect(classifyTrackedHref('https://mcp.interchouette.net/', 'interchouette.net')).toBe(
      'outbound_itc_click',
    );
    expect(classifyTrackedHref('https://interchouette.fr/', 'interchouette.net')).toBe(
      'outbound_itc_click',
    );
  });

  it('ignores same-site and unrelated outbound links', () => {
    expect(classifyTrackedHref('https://interchouette.net/about', 'interchouette.net')).toBeNull();
    expect(classifyTrackedHref('/privacy', 'interchouette.net')).toBeNull();
    expect(classifyTrackedHref('https://angular.dev/', 'interchouette.net')).toBeNull();
  });
});
