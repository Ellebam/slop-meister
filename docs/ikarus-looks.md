# Looks of the Ikarus page

The [Ikarus page](../host/ikarus/README.md) draws one scene. A look decides how that scene is painted. The galaxy is the only look on the page today and stays the default. This page says how one scene carries replaceable looks, which files a new look changes and what it costs on a phone.

## One scene, replaceable looks

The world (`sim.mjs`, `world.mjs`) holds the facts: bots, workers, plots, states, flights and events. It does not know any look. A look is one object from one module, as `theme.mjs` is for the galaxy. It gives the colours, the camera angle, the label colours and one drawing function for each kind of object, flight and event. Labels, card, Agents, Decisions and controls are the same code for every look.

`E.setLook(look)` puts another look on the running page. The fleet, the camera mode, the selection, the open panels and the stream stay. A look prepares itself once. A look with its own renderer gets a new canvas, because a canvas keeps the kind of its first graphics context, and the old one gives its memory back.

Garden, robots and factory need solid things with light, shadow and ink lines. The galaxy only adds light to a dark sky. So the three share one second renderer (`solid.mjs`), one robot (`robot.mjs`) and one set of state signs (`stage.mjs`), and each look file adds its own place and props. The galaxy keeps its renderer and its pixels.

## The same facts in every look

- A sign over the head names the state by its outline: circle for an agent that waits for you, diamond for a refusal or a failure, square with a tick for done, three balls for thinking, two bars for resting. Work needs no sign. Colour comes second.
- The galaxy shows work, thinking and rest only by colour and brightness. The outlines in the name labels fix that for every look at once.
- A look draws nothing that a reader could count as an agent, a ticket or an event when it is not one.
- One test puts the same recorded fleet through every look and compares what each one draws: agents, states, waiting agents, plots, progress and flights.

## What the first new look changes

Each file below `assets/web/ikarus` has an identical copy in `host/ikarus`.

| File | Change |
|---|---|
| `look-<name>.mjs` | New. The look itself. |
| `solid.mjs`, `robot.mjs`, `stage.mjs` | New with the first of the three looks, then shared. |
| `ui.mjs` | Lets a look place the objects on flat ground, set the lens and draw its own ground in place of the orbits. |
| `icons.mjs` | Lets a look place the mark of the tool on the robot and leave out the frame of a bot. |
| `labels.mjs` | Draws the outline of the state in the name label. |
| `style.css` | Takes the panel colours of the look, so light looks get dark text. |
| `ui-state.mjs`, `index.html` | Keep the choice on the device and offer it in the controls. |
| `app.mjs` | Loads the chosen look on demand. If that fails, the present look stays. |
| `server.mjs`, `release.mjs` in `host/ikarus` | Name the new files for the Node page. The Rust server takes them by itself. |
| `looks.test.mjs` in `host/ikarus` | Gains the comparison of facts. |

A second and a third look change only their own file, the list of looks and the two lists of served files. Build one look at a time.

## What a look costs on a phone

Measured on a Mac in Chromium with a phone screen, a network of 4 Mbit/s with 100 ms delay and a processor slowed four times. Each value is the middle of three runs. No real phone was measured, so measure one before the first new look ships.

| Look | Page, compressed | More than the galaxy | First picture |
|---|---|---|---|
| Galaxy | 100 KB | | 1.0 s |
| Garden | 141 KB | 41 KB | 1.4 s |
| Robots | 139 KB | 40 KB | 1.4 s |
| Factory | 139 KB | 39 KB | 1.4 s |

Half of the extra 40 KB is the shared part, so a phone that already has one new look loads about 20 KB for the next. The cost falls only on a device that chose the look. A device on the galaxy loads nothing new. Every look drew at least 30 pictures per second in this measurement.

Each new look draws 80 000 to 90 000 triangles for 18 agents. The limit is 120 000, which about 28 agents reach. Before a look ships it needs a simpler robot for distant or numerous agents.
