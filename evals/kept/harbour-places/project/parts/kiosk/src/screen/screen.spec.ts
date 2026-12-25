import { expect, it } from 'vitest';
import { describeScreen } from './screen.js';

it('names it', () => expect(describeScreen({ id: '1', label: 'a' })).toBe('1 a'));
