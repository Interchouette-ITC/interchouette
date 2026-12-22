import { TestBed } from '@angular/core/testing';
import { provideRouter } from '@angular/router';

import { contactMailtoHref } from '../../core/contact-email';
import { HomePage } from './home';

describe('HomePage', () => {
  beforeEach(async () => {
    await TestBed.configureTestingModule({
      imports: [HomePage],
      providers: [provideRouter([])],
    }).compileComponents();
  });

  it('renders identity and primary contact links', async () => {
    const fixture = TestBed.createComponent(HomePage);
    fixture.detectChanges();
    await fixture.whenStable();
    fixture.detectChanges();
    const el = fixture.nativeElement as HTMLElement;

    expect(el.querySelector('h1.name')?.textContent).toContain('Gregory Roussac');
    expect(el.querySelector('.promise')?.textContent).toContain('product teams');
    expect(el.querySelector('a[routerlink="/CV"], a[href="/CV"]')).toBeTruthy();
    expect(el.querySelector('a[href="https://github.com/Interchouette-ITC"]')).toBeTruthy();
    expect(el.querySelector(`a[href="${contactMailtoHref()}"]`)).toBeTruthy();
    expect(el.querySelector('svg.fa-signal-messenger')).toBeTruthy();
    expect(el.querySelector('a[href="https://rust.contact/"] svg.fa-crab')).toBeTruthy();
  });
});
