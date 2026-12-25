import { expect, it } from 'vitest';
import { describePrinter } from './printer.js';

it('names it', () => expect(describePrinter({ id: '1', label: 'a' })).toBe('1 a'));
