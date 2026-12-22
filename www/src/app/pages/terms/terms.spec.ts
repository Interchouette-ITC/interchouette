import { TestBed } from '@angular/core/testing';
import { provideRouter } from '@angular/router';

import { decodeContactEmail } from '../../core/contact-email';
import { TermsPage } from './terms';

describe('TermsPage', () => {
  beforeEach(async () => {
    await TestBed.configureTestingModule({
      imports: [TermsPage],
      providers: [provideRouter([])],
    }).compileComponents();
  });

  it('renders the terms heading, tabs, and home link', () => {
    const fixture = TestBed.createComponent(TermsPage);
    fixture.detectChanges();
    const el = fixture.nativeElement as HTMLElement;

    expect(el.querySelector('h1')?.textContent).toMatch(/terms/i);
    expect(el.querySelector('[role="tablist"]')).toBeTruthy();
    expect(el.querySelectorAll('[role="tab"]').length).toBe(5);
    expect(el.querySelector('#terms-panel-intro')).toBeTruthy();
    expect(el.querySelector('app-page-brand-mark')).toBeTruthy();
    expect(el.querySelector('a.back[routerlink="/"], a.back[href="/"]')).toBeTruthy();
  });

  it('switches tab panels when a tab is clicked', () => {
    const fixture = TestBed.createComponent(TermsPage);
    fixture.detectChanges();
    const el = fixture.nativeElement as HTMLElement;

    const legalTab = el.querySelector('#terms-tab-legal') as HTMLButtonElement;
    legalTab.click();
    fixture.detectChanges();

    const legalPanel = el.querySelector('#terms-panel-legal') as HTMLElement;
    const introPanel = el.querySelector('#terms-panel-intro') as HTMLElement;
    expect(legalPanel).toBeTruthy();
    expect(introPanel).toBeTruthy();
    expect(legalPanel.hasAttribute('hidden')).toBe(false);
    expect(introPanel.hasAttribute('hidden')).toBe(true);
    expect(legalTab.getAttribute('aria-selected')).toBe('true');
  });

  it('shows public company details on the contact tab', async () => {
    const fixture = TestBed.createComponent(TermsPage);
    fixture.detectChanges();
    await fixture.whenStable();
    fixture.detectChanges();
    const el = fixture.nativeElement as HTMLElement;

    const contactTab = el.querySelector('#terms-tab-contact') as HTMLButtonElement;
    contactTab.click();
    fixture.detectChanges();

    const contactPanel = el.querySelector('#terms-panel-contact') as HTMLElement;
    expect(contactPanel.hasAttribute('hidden')).toBe(false);
    expect(contactPanel.textContent).toContain('Company details');
    expect(contactPanel.textContent).toContain('sole proprietorship');
    expect(contactPanel.textContent).toContain('88373479');
    expect(contactPanel.textContent).toContain('NL004592435B52');
    expect(contactPanel.textContent).toContain('Hilversum, The Netherlands');
    expect(contactPanel.textContent).toContain(decodeContactEmail());
    expect(el.querySelector('.meta')?.textContent).toContain('22 December 2026');
  });
});
