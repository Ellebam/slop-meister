import { expect, it } from 'vitest';
import { describeLanguage } from './language.js';

it('names it', () => expect(describeLanguage({ id: '1', label: 'a' })).toBe('1 a'));
