# Public page

Every station has a page at `http://<address>:8000/p/<station>`, where anybody who may listen to the station can play it, see what is on, and request songs. **On air** shows its address and a QR code, and **Settings** has the switch that turns the page on and off.

![Editor of the public page](images/public-page.webp)

The tab **Public page** of the station changes how it looks, with a preview of every change before you save:

- **Look:** light or dark, accent color, and as background the colors of the music, one color, a gradient, or a picture that can be faded and blurred.
- **Arrangement:** one or two columns, on the left, in the center or on the right, with or without a panel behind, and the shape and size of the cover.
- **Parts:** header with logo, cover, title, progress, play button, requests, songs played before, a text, links, and the link for other players. Each one can be switched off or moved.

The page also has the code to insert the player in another website.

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
| `.rc-player`, `.rc-play`, `.rc-volume` | Player |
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
