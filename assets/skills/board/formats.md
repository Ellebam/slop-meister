# Board question formats

The [board skill](SKILL.md) links here for the shape of a question file.

Pick the format by the shape of the decision. Most decisions are not a single choice.

| The decision | Format | Answer `value` |
|---|---|---|
| One of a few fixed options | `options` alone | `choice` and `option` instead |
| Any subset, such as which tickets go into a slot | `"input":{"type":"multiple"}` with two to six options | `[1,3]` in posted order |
| An order of priority | `"input":{"type":"rank"}` with two to six options | `[3,1,2]` in preferred order |
| An amount, such as a cost cap or a count | `"input":{"type":"number","min":0,"max":50}`, no options | `20` |
| A window or bounds | `"input":{"type":"range","min":0,"max":24}`, no options | `[8,17]`, both ends inclusive |
| Open, only a written answer fits | no `options` and no `input` | `null` with the `note` |

Add a table when options differ in more than one attribute, such as cost, time and risk, instead of packing those into each option text: `"table":{"headers":["Route","Days","Risk"],"rows":[["Local","2","Low"],["Remote","4","Medium"]]}`. A table has one to four headers and one to six rows of matching width, each cell at most 200 characters. Ask two independent decisions as two questions, never as combined option texts.

Sliders use whole numbers in steps of one. The limits must be within -1,000,000 and 1,000,000, and the maximum may exceed the minimum by at most 100.

```json
{"title": "task-12: tickets for slot 2", "context": "Slot 2 takes up to three tickets.", "recommendation": "12, 15 and 19, they share the parser.", "options": ["12 parser cleanup", "15 parser errors", "17 docs", "19 parser tests"], "input": {"type": "multiple"}}
```

## A step failed

```json
{"title":"Report worker could not download today’s figures. Which copy should I use?","context":"The report site is down, so I could not download today’s figures. Yesterday’s copy is available.","recommendation":"Wait for today’s figures so the totals are current.","options":["Wait and try again when the site is back.","Use yesterday’s copy now and mark its date on the report."]}
```

## Images

Add evidence screenshots, such as the phone and desktop views of a change, with `--image <file>` on `post`, once per image. A question takes at most four PNG or JPEG files of at most 1 MiB each, shown in the order you name them. `post` refuses another type, a cut file or a larger one before it sends anything. The board deletes them when the question is answered, removed or withdrawn. The keep-off rule covers images too, so crop or leave out every secret or credential before you post.
