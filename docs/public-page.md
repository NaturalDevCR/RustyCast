# Public page

Every station has a page at `http://<address>:8000/p/<station>`, where anybody who may listen to the station can play it, see what is on, and request songs. **On air** shows its address and a QR code, and **Settings** has the switch that turns the page on and off.

![Editor of the public page](images/public-page.webp)

The tab **Public page** of the station changes how it looks, with a preview of every change before you save:

- **Look:** light or dark, accent color, and as background the colors of the music, one color, a gradient, or a picture that can be faded and blurred.
- **Arrangement:** one or two columns, on the left, in the center or on the right, with or without a panel behind, and the shape and size of the cover.
- **Parts:** header with logo, cover, title, progress, play button, requests, songs played before, a text, links, and the link for other players. Each one can be switched off or moved.

The page also has the code to insert the player in another website.

## Songs that are missing

With **Accept songs that are missing**, under **Requests** in the settings of the station, whoever does not find a song on the page can ask for it with title, artist and a note. It is off at first and needs **Accept requests**. The limits per device and per address are the same as for requests, but both are counted separately.

These wishes wait in the tab **Requests**, under **To be found**. The same song is only there once, with the number of listeners who asked for it. Operators can:

- **Search in Downloads**, with the [download module](downloads.md). Artist and title are already filled in. Only managers and administrators see this button, because only they can download.
- Choose **We have it** and say which song of the library it is. If the library has one that fits, for example because somebody has just added it, RustyCast offers it.
- **Reject** it. Nobody can ask for the same song again for 30 days.

Asking again from the same device does not count as another listener or send another notification. A changed note is saved.

Listeners see on the page whether the song is being looked for, was added or was rejected. An added song can be requested like any other if it is in a playlist whose songs guests may request.

## Likes and dislikes

With **Let listeners rate songs** in the settings of the station, two buttons next to the play button say whether somebody likes the current song. It is off at first. Each device has one vote for a song and can change it or take it back. Listeners do not see the votes of others.

The votes appear in the [music library](library.md#votes). Each listener vote is stored under a different code for each song. The device codes stored with requests and wishes cannot be used to link these votes. RustyCast forgets the IP addresses after a day.

## Your own CSS

Your styles come after those of the page. These class names stay the same between versions:

| Class | Part |
| --- | --- |
| `.rc-page` | The whole page |
| `.rc-background` | The background, unless it takes the colors of the music |
| `.rc-content` | Everything that is on the background |
| `.rc-header`, `.rc-logo`, `.rc-name`, `.rc-description` | Header |
| `.rc-now` | Group of cover, title, progress and play button |
| `.rc-cover`, `.rc-track`, `.rc-title`, `.rc-artist`, `.rc-progress` | Current song |
| `.rc-player`, `.rc-play`, `.rc-votes`, `.rc-volume` | Player |
| `.rc-requests`, `.rc-recent`, `.rc-text`, `.rc-links`, `.rc-apps` | The other parts |

The colors are variables, for example:

```css
:root {
  --ink: #fff8e7; /* texts */
  --bg: #20140f; /* behind everything */
}
.rc-title {
  font-family: Georgia, serif;
}
```

Rules without `!important` win over those of the page. Fonts and pictures can come from any `https:` address.

## Your own JavaScript

The script starts when the page is ready. The page sends the event `rustycast` to the document at the start and every few seconds, with the same data as `GET /api/v1/public/<station>`:

```js
document.addEventListener('rustycast', (event) => {
  const song = event.detail.now
  document.title = song ? `${song.title} · ${event.detail.name}` : event.detail.name
})
```

Other scripts can be loaded from any `https:` address. The browser refuses `eval` and scripts inside HTML attributes.

> **Only add code that you trust.** It runs at the same address as the panel, so it could act on behalf of anybody who opens the page while logged in. That is why only administrators can change it. The preview does not run it.
