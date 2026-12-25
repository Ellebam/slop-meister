import { expect, it } from 'vitest';
import { describeTicket } from './ticket.js';

it('names it', () => expect(describeTicket({ id: '1', label: 'a' })).toBe('1 a'));
