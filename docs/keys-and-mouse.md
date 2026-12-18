# Keys and the mouse

Every key STAR/CORD knows, in the order the `?` overlay prints them. This file
is generated from the table in `src/ui/keymap.rs`, and a test fails if the two
disagree.

A key is offered to the focused module first and to the global table second, so
a binding under a module heading works while that module has focus and the
global ones work from everywhere. The composer is the exception: while it has
focus it takes raw keys, because `d` in a sentence is a letter. Every
`alt+…` falls through it, which is what keeps the module keys working
mid-word, and no plain letter is needed to leave it, so nothing you type can
strand you.

## navigation

_everywhere_

| key | what it does |
|---|---|
| `tab`          | next module |
| `shift+tab`    | previous module |
| `alt+1`        | the servers |
| `alt+2`        | the channels |
| `alt+3`        | the conversation |
| `alt+4 / i`    | write a message |
| `alt+5`        | the members |
| `up / k`       | up one |
| `down / j`     | down one |
| `shift+up/K`   | up ten |
| `shift+down/J` | down ten |
| `pgup`         | page up |
| `pgdn`         | page down |
| `home / gg`    | to the top |
| `end / G`      | to the bottom |
| `enter`        | open |
| `esc`          | back, or mark read |
| `[`            | previous server |
| `]`            | next server |
| `alt+up`       | previous unread |
| `alt+down`     | next unread |
| `alt+left`     | where you were |
| `alt+right`    | forward again |
| `alt+i`        | the inbox |
| `ctrl+k`       | jump to anything |
| `ctrl+f / /`   | search here |
| `alt+f`        | search the server |

## lists

_in the server list, the channel list, the member list_

| key | what it does |
|---|---|
| `h / l`        | fold, unfold |

## chat

_in the conversation_

| key | what it does |
|---|---|
| `r`            | reply |
| `R`            | reply without ping |
| `e`            | edit mine |
| `d`            | delete mine |
| `+`            | react |
| `y`            | copy the text |
| `Y`            | copy the link |
| `ctrl+y`       | copy a jump link |
| `o`            | open elsewhere |
| `enter`        | view attachment |
| `space`        | reveal, or a thread |
| `u`            | go to the quoted |
| `p`            | pin, unpin |
| `P`            | what is pinned |
| `m`            | mark read |
| `ctrl+u`       | load older |
| `ctrl+e`       | to the newest |

## composer

_in the composer_

| key | what it does |
|---|---|
| `enter`        | send |
| `shift+enter`  | new line |
| `alt+enter`    | new line as well |
| `up`           | edit the last |
| `ctrl+u`       | clear it |
| `ctrl+e`       | emoji |
| `ctrl+g`       | a GIF |
| `alt+a`        | attach a file |
| `ctrl+v`       | paste a picture |
| `esc`          | cancel |

## pickers

_in a picker_

| key | what it does |
|---|---|
| `enter`        | use this one |
| `ctrl+g`       | emoji to GIFs |
| `esc`          | close |

## media viewer

_in the media viewer_

| key | what it does |
|---|---|
| `h`            | previous |
| `l`            | next |
| `s`            | save it |
| `z`            | fit, actual size |
| `o`            | open elsewhere |
| `y`            | copy its link |
| `esc`          | close |

## modules

_everywhere_

| key | what it does |
|---|---|
| `alt+m`        | open, close members |
| `alt+s`        | module settings |

## appearance

_everywhere_

| key | what it does |
|---|---|
| `alt+t`        | next theme |
| `alt+shift+t`  | previous theme |
| `alt+u`        | timestamps |
| `alt+v`        | avatars |
| `alt+n`        | animate GIFs |

## application

_everywhere_

| key | what it does |
|---|---|
| `? / F1`       | this list |
| `ctrl+r`       | reconnect now |
| `alt+p`        | your status |
| `ctrl+l`       | redraw the screen |
| `q / ctrl+c`   | quit |

## the mouse

| where | gesture | what it does |
|---|---|---|
| chat     | wheel                 | scroll three rows |
| chat     | click                 | select a message |
| chat     | click a picture       | view it, or open it |
| chat     | click a video         | play it |
| chat     | click, in the inbox   | open that one |
| chat     | double-click a file   | open it |
| chat     | click a reaction      | add or remove yours |
| chat     | click a link          | open it |
| chat     | click the ↩ line      | go to the quoted |
| chat     | click ↓ n new         | jump to the newest |
| chat     | right-click           | what can be done |
| chat     | drag the scrollbar    | scroll to anywhere |
| lists    | click, wheel          | choose one |
| lists    | double-click          | open a channel |
| lists    | click a category      | fold or unfold it |
| composer | click                 | place the caret |
| composer | click a chip's ×      | drop the attachment |
| modules  | click a folded list   | open it |
| modules  | click a header word   | what the word says |
| status   | click ? help          | open this list |
| status   | click the channel     | jump to anything |
| status   | click the state       | reconnect now |
