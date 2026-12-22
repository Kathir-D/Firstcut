# Firstcut UI design brief

- **Owner:** ui
- **Date:** 2026-12-22
- **Applies to:** every screen in `crates/firstcut-ui` and the window setup in `apps/firstcut`

A sports shooter opens Firstcut after a game with 700 to 3,000 frames. They judge each photo in
less than a second and press a key. The photo is the interface. Everything else must be easy to
find, easy to read at arm's length, and neutral in colour.

The owner's reference is the Finder Gallery view (`finder-gallery-macos27.png`): one dark field, a
large photo, a filmstrip below it, an inspector on the right, and a toolbar in the title bar.

## 1. What we take from other tools

| Tool | What we take | Why | What we leave |
| --- | --- | --- | --- |
| Finder Gallery, Apple Photos [1] | One dark field with no lines between toolbar, photo and strip. The selected frame sits on a gray plate. Inspector rows have the label left, the value right, and a thin divider. Icon groups in the toolbar. | It is the owner's reference and it keeps the eye on the photo. | Translucent glass. Decision D10 excludes it. |
| Photo Mechanic [2] | Neutral cells. The file name and the rating sit below each contact-sheet frame. A status bar carries counts. | Shooters know this layout. File names matter when a desk asks for a frame number. | The coloured class bar below each frame. It puts a large area of colour beside the photo. |
| FastRawViewer [3] | The exposure is on screen all the time, in one line. The histogram is the first item in the right column. | A cull decision often depends on shutter speed and ISO. | The red tint on selected cells. The dense icon rows. |
| Lightroom Classic [4] | Rejected frames are dimmed in the filmstrip and in the grid. The loupe shows them normally. The filmstrip stays on screen in Compare. The keys G, E, C, P, X, U and 1 to 5. | The eye skips rejected frames, but a second look is still honest. | The module bar. |
| Capture One, Cull window [5] | The rating sits below the photo with the file name and the exposure. One view switch, one main button. Colour appears only when it carries a state. | It is the closest match to our task: import, cull, done. | The orange accent. |
| Narrative Select [6] | The position ("4 of 11") sits near the strip. The app says that a reject does not delete. | Users fear data loss in a cull tool. | Floating face panels. We have no face data. |
| Aftershoot [7] | A shortcut sheet with groups and plain names. We group by task; Aftershoot groups mostly by view. | Users look for "how do I rate", not for a command id. | Automatic scores. |

Sources:

1. Apple, *Photos User Guide*, <https://support.apple.com/guide/photos/welcome/mac>. Apple, *Human
   Interface Guidelines*: [typography](https://developer.apple.com/design/human-interface-guidelines/typography),
   [settings](https://developer.apple.com/design/human-interface-guidelines/settings),
   [toolbars](https://developer.apple.com/design/human-interface-guidelines/toolbars).
2. Camera Bits support: <https://docs.camerabits.com/support/solutions/articles/48000207551>,
   <https://docs.camerabits.com/support/solutions/articles/48001142942>,
   <https://docs.camerabits.com/support/solutions/articles/48001143067>.
3. FastRawViewer: <https://www.fastrawviewer.com/>, <https://www.fastrawviewer.com/usermanual20>.
4. <https://www.peachpit.com/articles/article.aspx?p=1309257&seqNum=4>,
   <https://www.lightroomqueen.com/community/threads/rejected-photos.47902/>,
   <https://glensmith.co.uk/lightroom/lightroom-library-views>.
5. <https://lifeafterphotoshop.com/capture-one-23-cull-tool-how-does-this-new-feature-work-and-how-useful-is-it/>.
6. Narrative help: <https://help.narrative.so/en/articles/7337367-use-ratings-to-select-your-images>,
   <https://help.narrative.so/en/articles/8119179-using-scenes-in-narrative>.
7. <https://support.aftershoot.com/en/articles/5227867-keyboard-shortcuts-in-aftershoot>.

We looked at the published screenshots of these tools. No asset, icon or text is copied.

## 2. Rules

### Type

Inter, in two weights. Sentence case everywhere. No headings in capitals.

| Use | Size | Weight |
| --- | --- | --- |
| Welcome title | 22 | Semibold |
| Dialog title | 15 | Semibold |
| Window title, section heading, table total | 13 | Semibold |
| Body, buttons, menus, form labels, status line | 13 | Regular |
| Inspector rows, captions, help text, second line of the window title | 12 | Regular |

Nothing is smaller than 12, except inside a key cap. macOS uses 13 for body text.

### Colour

- Every surface is a pure, opaque gray (red, green and blue are equal). D10 allows dark translucent
  panels. We use opaque ones, because a photo that shines through a panel tints the gray that a
  photographer judges colour against.
- The gray of the window is fixed. The user's "Gray behind the photo" setting changes only the area
  behind the photo.

| Surface | Gray | Text on it | Contrast |
| --- | --- | --- | --- |
| Window | 31 | 226 / secondary 160 | 12.7 / 6.3 |
| Inspector, dialogs | 42 | 226 / 160 | 11.1 / 5.5 |
| Control | 62 | 226 | 8.3 |
| Selection plate | 84 | white | 7.6 |
| Default button | `#2F6FD0` | white | 4.9 |

- **Blue** marks the default button and a control that is on. It appears in dialogs and in Settings
  only, never in the cull view.
- **Green** is a keep. **Red** is a reject or a permanent delete. **Amber** is a warning before a
  file operation. Colour labels use their own five colours.
- The selected photo has a gray plate, not a colour.
- **Overlays.** Focus points are white with a dark outline. Clipped highlights are red and clipped
  shadows are blue, as in Lightroom and Capture One. They mark each clipped pixel inside the photo. A
  reject is a cross outside the photo, so the two do not look the same.
- **Keyboard focus** is a light gray outline of 1.5 points around the control.

### Rating states

All marks are outside the photo, except the Keep-mode ring, which is on the edge of the frame.

| State | Stars mode | Keep mode | Photo in the strip and grid |
| --- | --- | --- | --- |
| No decision | No mark, no ring. "Unrated" in words | No mark, no ring. "Not marked" in words | Normal |
| 1 to 5 stars | That number of light-gray stars | The keep or not-keep mark it maps to | Normal |
| Pick | Light-gray flag | Green check and green ring | Normal |
| Reject | Red cross | Red cross and red ring | Dimmed, still readable |
| Colour label | Small dot beside the marks | The same | Normal |
| Current photo | Gray plate behind the frame | The same, with its ring | Normal |

A photo has one answer: a keep removes the reject, and a reject removes the keep. In Keep mode a
photo with too few stars for a keep is "not marked", because "unrated" is wrong for it.

A keep has a check and a ring, so the state does not depend on colour alone. The loupe never dims a
photo. With auto-advance on, the strip shows the mark on the photo that was just rated.

### Space

- A 4-point grid. 8 inside a group, 16 between groups, 20 for dialog margins.
- Toolbar 52 in the macOS title bar and 48 elsewhere. Status line 28, filmstrip 108, inspector 264.
- Corner radius: 5 for controls, 6 for plates, 10 for dialogs. The photo has square corners, because
  a corner can be a reason to reject a frame.
- No box around content that spacing can separate.

### Icons

Lucide (ISC licence), a small subset in one font file. An icon has one meaning. Every icon button
has a tooltip with its name and its key. Stars, flags and the reject cross are glyphs from the same
file, not text characters. An icon is centred by its ink, not by the box of its glyph.

### Words

Short, in sentence case, and about the photos. No command ids, no version history, no internal
terms. A message says what happened, and what to do only when the user can do something. Keys use
the symbols of the platform: `⇧⌘Z` on macOS, `Ctrl+Shift+Z` on Windows and Linux.

## 3. The cull window

**Window.** On macOS the toolbar is the title bar and the menus are in the system menu bar. The
close, minimise and zoom buttons sit at the left of the toolbar. An empty part of the toolbar moves
the window, and a double-click zooms it. In full screen the toolbar uses the full width. Windows and
Linux keep a normal title bar and a menu row.

**Toolbar.** Left: open a folder, previous and next batch, then the shoot name with "Batch 4 of 157" below it.
Right: Stars or Keep, the view switch, the inspector button, and Finish. All are gray. The one that
is on has a lighter plate. Below a width of 720 the Stars or Keep switch goes first; the Photo menu
has it too.

**Loupe.** The photo and nothing on top of it. Overlays appear only when the user turns them on.

**Zoom and sharpness.** Z, or a click, goes to 100% (one photo pixel on one screen pixel) and back.
A click zooms at the pointer. Z zooms at the camera's focus point, or at the centre when the file has
none, because the focus is what the user checks at 100%.
The scroll wheel zooms at the pointer and a drag moves the photo. "Keep zoom on next photo" holds
the zoom and the place, so the user can compare eyes from frame to frame. The status line shows the
zoom in percent when it is not "fit". If only a soft preview is ready, the status line says "Loading
full detail…" after a quarter of a second, so nobody judges sharpness on a soft image.

**Status line.** Left: file name and exposure. Centre: the rating of the current photo, or
"Unrated". Right: the position in the batch and the counts of the shoot. A photo with a pick and
no rating counts as "picked", not as "unrated". Photos below a keep are one count in the user's own
unit: "3 under 4 stars". A narrow window drops the counts, then the aperture, then the ISO. It replaces the black box
that covered the photo. H still shows and hides the counts.

**Filmstrip.** Each frame keeps its own shape. The gaps are equal. A thin line separates two
batches. The current photo moves to the middle.

**Grid.** The frames of the batch, at a size the user sets with a slider in the status line. The
size does not change from batch to batch. File name left, rating right, below each frame.

**Compare.** C steps through two photos (this one and the next), three (previous, this one, next),
and off. `⌥C` and `⌥⇧C` give three and four. Zoom and pan are linked. The current pane has the gray
plate behind its name. At fit the photos stand close together in the middle. A batch with one photo says that there is nothing to compare. The filmstrip
stays.

**Inspector.** File name, histogram, then rows in groups. The histogram shows brightness like a
Canon body. A small switch changes it to red, green and blue.

## 4. The other screens

**Welcome.** The name, one button to open a folder, a quieter one for a typed path, and the last
eight shoots with their number of photos. File → Open Recent has the same shoots. Two shoots with the same name also show the folder they are in.

**Open Folder.** The system's own panel. "Open Path…" in the File menu takes a typed path: it
lists the folders that match and says so below the field when there is no such folder. A memory
card with more than one shoot asks which one to open.

**First open.** A folder that was never opened asks two things over the darkened photo: "Batch by"
(Plays or Bursts) and "Rate with" (Stars or Keep). Return accepts. There is no Cancel, because each
answer can be changed later. A folder that was opened before does not ask.

**Batches.** `B` or the last button of the view switch. One cover for each batch, with its number and
time, then its photos. The arrows move without a visit to the batch, Return opens it, and the rating
keys do nothing here. `⌘L` asks for a batch number from any view.

**Dialogs.** A dialog stands below the toolbar. The title at the top left, the buttons at the bottom right, the default button last.
Return presses the default button and Escape cancels. A dialog that is taller than the window
scrolls its content, never its buttons. The photo behind it stays visible but darker.
Scrolled text fades over half a row. Photos in the grid and the filmstrip never fade: nothing dark
goes over a photo.

**Finish.** The same frame for each step:

1. *Finish*: a table with the photos to keep and the others. In Stars mode a pick alone is not a
   keep, so an amber line gives the number of picked photos that are not kept. "Undo Last Finish" is at the left of
   the buttons when there is one.
2. *Choose what happens to the photos*: two menus, one for each group.
3. *Check before you finish*: how many photos and other files move, and where. Then the warnings and the
   files, each in a list that scrolls.
4. *Finishing*: a progress bar with the number of files, and Stop.
5. *Finished*: what was done, what was not started, and each file that failed with its reason. "Undo
   Finish" is here.

A permanent delete has a red button with the number of photos: "Delete 214 photos". Return does not
press it. The user types DELETE first, if that setting is on.

**Reject whole batch.** One question with the number of photos that change. It leaves rated photos
alone.

**Settings.** Five tabs with icons, then form rows: the label at the right edge of the left column,
the control in the right column. The window behind is not dimmed while the user moves "Gray behind
the photo", so the result is visible. A change applies at once, so the only button is Done.

**Shortcuts.** Two columns, grouped by task, with key caps. The `?` key opens it. Keep mode shows its
own keys first and the star keys after them.

**Loading and errors.** "Loading…" where the photo will be. A photo that cannot open says "Could not
open this photo" and the reason, and the user can still rate it. An error is a small dialog with the
problem and one button. No illustration.

## 5. Not in this work

The second round of the boundary review (the owner labels Plays boundaries by eye) and notarization.

## 6. Review

An independent reviewer, who did not write the UI, checks real screenshots after each round of
visible changes. The rule is in `AGENTS.md`.
