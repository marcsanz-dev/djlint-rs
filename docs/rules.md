<!-- Written by tools/make_docs.py: change that, not this file. -->

# Rules

djlint-rs has the 65 rules of djLint, under the same codes. The first letter says what a rule is about and which [profiles](configuration.md#profiles) run it.

Turn one off with `--ignore H021`, and one that is off by default on with `--include H017`. Both take several codes with commas between them, and have a [setting](configuration.md) of the same name.

*Why?* leads to what djLint's documentation says of the rule.

## HTML

They run under every profile, and without one. `angular` leaves out H012 and H026.

### H005

Html tag should have a non-empty lang attribute. [Why?](https://djlint.com/docs/linter/#h005)

Reported:

```html+django
<!DOCTYPE html>
<html>
</html>
```

Not reported:

```html+django
<!DOCTYPE html>
<html lang="en">
</html>
```

### H006

Img tag should have height and width attributes. [Why?](https://djlint.com/docs/linter/#h006)

Off by default: turn it on with `--include H006`.

Reported:

```html+django
<img src="cat.png" alt="A cat">
```

Not reported:

```html+django
<img src="cat.png" alt="A cat" width="120" height="80">
```

### H007

&lt;!DOCTYPE ... > should be present before the html tag. [Why?](https://djlint.com/docs/linter/#h007)

Reported:

```html+django
<html lang="en">
</html>
```

Not reported:

```html+django
<!DOCTYPE html>
<html lang="en">
</html>
```

### H008

Attributes should be double quoted. [Why?](https://djlint.com/docs/linter/#h008)

Reported:

```html+django
<p class='intro'>Hello</p>
```

Not reported:

```html+django
<p class="intro">Hello</p>
```

### H009

Tag names should be lowercase. [Why?](https://djlint.com/docs/linter/#h009)

Reported:

```html+django
<P>Hello</P>
```

Not reported:

```html+django
<p>Hello</p>
```

### H010

Attribute names should be lowercase. [Why?](https://djlint.com/docs/linter/#h010)

Reported:

```html+django
<p CLASS="intro">Hello</p>
```

Not reported:

```html+django
<p class="intro">Hello</p>
```

### H011

Attribute values should be quoted. [Why?](https://djlint.com/docs/linter/#h011)

Reported:

```html+django
<p class=intro>Hello</p>
```

Not reported:

```html+django
<p class="intro">Hello</p>
```

### H012

There should be no spaces around attribute =. [Why?](https://djlint.com/docs/linter/#h012)

Reported:

```html+django
<p class = "intro">Hello</p>
```

Not reported:

```html+django
<p class="intro">Hello</p>
```

### H013

Img tag should have an alt attribute. [Why?](https://djlint.com/docs/linter/#h013)

Reported:

```html+django
<img src="cat.png">
```

Not reported:

```html+django
<img src="cat.png" alt="A cat">
```

### H014

Found extra blank lines. [Why?](https://djlint.com/docs/linter/#h014)

Reported:

```html+django
<p>One</p>



<p>Two</p>
```

Not reported:

```html+django
<p>One</p>

<p>Two</p>
```

### H015

Follow h tags with a line break. [Why?](https://djlint.com/docs/linter/#h015)

Reported:

```html+django
<h1>News</h1><p>Today</p>
```

Not reported:

```html+django
<h1>News</h1>
<p>Today</p>
```

### H016

Missing title tag in html. [Why?](https://djlint.com/docs/linter/#h016)

Reported:

```html+django
<!DOCTYPE html>
<html lang="en">
<head>
    <meta name="description" content="A shop">
</head>
<body></body>
</html>
```

Not reported:

```html+django
<!DOCTYPE html>
<html lang="en">
<head>
    <title>Shop</title>
    <meta name="description" content="A shop">
</head>
<body></body>
</html>
```

### H017

Void tags should be self closing. [Why?](https://djlint.com/docs/linter/#h017)

Off by default: turn it on with `--include H017`.

Reported:

```html+django
<br>
```

Not reported:

```html+django
<br />
```

### H018

Void tags are self closing by nature and must end with ">", not "/>" [Why?](https://djlint.com/docs/linter/#h018)

Off by default: turn it on with `--include H018`.

Reported:

```html+django
<br />
```

Not reported:

```html+django
<br>
```

### H019

Replace 'javascript:abc()' with on_ event and real url. [Why?](https://djlint.com/docs/linter/#h019)

Reported:

```html+django
<a href="javascript:save()">Save</a>
```

Not reported:

```html+django
<button type="button" onclick="save()">Save</button>
```

### H020

Empty tag pair found. Consider removing. [Why?](https://djlint.com/docs/linter/#h020)

Reported:

```html+django
<div></div>
```

Not reported:

```html+django
<div>Hello</div>
```

### H021

Inline styles should be avoided. [Why?](https://djlint.com/docs/linter/#h021)

Reported:

```html+django
<p style="color: red">Hello</p>
```

Not reported:

```html+django
<p class="warning">Hello</p>
```

### H022

Use HTTPS for external links. [Why?](https://djlint.com/docs/linter/#h022)

Reported:

```html+django
<a href="http://example.com">Example</a>
```

Not reported:

```html+django
<a href="https://example.com">Example</a>
```

### H023

Do not use entity references. [Why?](https://djlint.com/docs/linter/#h023)

Reported:

```html+django
<p>Caf&eacute;</p>
```

Not reported:

```html+django
<p>Café</p>
```

### H024

Omit type on scripts and styles. [Why?](https://djlint.com/docs/linter/#h024)

Reported:

```html+django
<script type="text/javascript" src="shop.js"></script>
```

Not reported:

```html+django
<script src="shop.js"></script>
```

### H025

Tag seems to be an orphan. [Why?](https://djlint.com/docs/linter/#h025)

Reported:

```html+django
<div>
    <p>Hello
</div>
```

Not reported:

```html+django
<div>
    <p>Hello</p>
</div>
```

### H026

Empty id and class tags can be removed. [Why?](https://djlint.com/docs/linter/#h026)

Reported:

```html+django
<p class="">Hello</p>
```

Not reported:

```html+django
<p>Hello</p>
```

### H029

Consider using lowercase form method values. [Why?](https://djlint.com/docs/linter/#h029)

Reported:

```html+django
<form method="POST"></form>
```

Not reported:

```html+django
<form method="post"></form>
```

### H030

Consider adding a meta description. [Why?](https://djlint.com/docs/linter/#h030)

Reported:

```html+django
<!DOCTYPE html>
<html lang="en">
<head>
    <title>Shop</title>
</head>
<body></body>
</html>
```

Not reported:

```html+django
<!DOCTYPE html>
<html lang="en">
<head>
    <title>Shop</title>
    <meta name="description" content="A shop">
</head>
<body></body>
</html>
```

### H033

Extra whitespace found in form action. [Why?](https://djlint.com/docs/linter/#h033)

Reported:

```html+django
<form action=" /search "></form>
```

Not reported:

```html+django
<form action="/search"></form>
```

### H036

Do not use br tags for spacing. [Why?](https://djlint.com/docs/linter/#h036)

Reported:

```html+django
<p>One</p>
<br>
<br>
<p>Two</p>
```

Not reported:

```html+django
<p>One</p>
<p>Two</p>
```

### H037

Duplicate attribute found. [Why?](https://djlint.com/docs/linter/#h037)

Reported:

```html+django
<p class="intro" class="big">Hello</p>
```

Not reported:

```html+django
<p class="intro big">Hello</p>
```

### H041

Tag is closed in a different template block than it was opened. [Why?](https://djlint.com/docs/linter/#h041)

Reported:

```html+django
{% block body %}
    <div>
{% endblock %}
{% block footer %}
    </div>
{% endblock %}
```

Not reported:

```html+django
{% block body %}
    <div>Hello</div>
{% endblock %}
{% block footer %}
{% endblock %}
```

### H042

Label for attribute has no matching element id in this file. [Why?](https://djlint.com/docs/linter/#h042)

Reported:

```html+django
<label for="mail">Email</label>
<input id="email">
```

Not reported:

```html+django
<label for="email">Email</label>
<input id="email">
```

### H043

Button tag should have a type attribute. [Why?](https://djlint.com/docs/linter/#h043)

Reported:

```html+django
<button>Save</button>
```

Not reported:

```html+django
<button type="submit">Save</button>
```

### H044

Thead should not mix th and td cells. [Why?](https://djlint.com/docs/linter/#h044)

Reported:

```html+django
<table>
    <thead>
        <tr><th>Name</th><td>Price</td></tr>
    </thead>
</table>
```

Not reported:

```html+django
<table>
    <thead>
        <tr><th>Name</th><th>Price</th></tr>
    </thead>
</table>
```

### H045

Iframe tag should have a title attribute. [Why?](https://djlint.com/docs/linter/#h045)

Reported:

```html+django
<iframe src="map.html"></iframe>
```

Not reported:

```html+django
<iframe src="map.html" title="Map"></iframe>
```

### H046

Tabindex should not be positive. [Why?](https://djlint.com/docs/linter/#h046)

Reported:

```html+django
<div tabindex="3">Menu</div>
```

Not reported:

```html+django
<div tabindex="0">Menu</div>
```

### H047

Aria-hidden should not be set on a focusable element. [Why?](https://djlint.com/docs/linter/#h047)

Reported:

```html+django
<a href="/cart" aria-hidden="true">Cart</a>
```

Not reported:

```html+django
<a href="/cart">Cart</a>
```

### H048

Aria attribute is not one the specification defines. [Why?](https://djlint.com/docs/linter/#h048)

Reported:

```html+django
<input id="q" aria-labeledby="q-label">
```

Not reported:

```html+django
<input id="q" aria-labelledby="q-label">
```

### H049

Viewport should not stop the page being zoomed. [Why?](https://djlint.com/docs/linter/#h049)

Reported:

```html+django
<meta name="viewport" content="width=device-width, user-scalable=no">
```

Not reported:

```html+django
<meta name="viewport" content="width=device-width, initial-scale=1">
```

### H050

Element is obsolete and should be replaced. [Why?](https://djlint.com/docs/linter/#h050)

Reported:

```html+django
<center>Hello</center>
```

Not reported:

```html+django
<p class="centered">Hello</p>
```

### H051

Role is not one ARIA defines for markup. [Why?](https://djlint.com/docs/linter/#h051)

Reported:

```html+django
<div role="buton">Save</div>
```

Not reported:

```html+django
<div role="button">Save</div>
```

### H052

Meta refresh should not reload or redirect the page on a timer. [Why?](https://djlint.com/docs/linter/#h052)

Reported:

```html+django
<meta http-equiv="refresh" content="30">
```

Not reported:

```html+django
<a href="">Reload</a>
```

### H053

Id is used more than once in the file. [Why?](https://djlint.com/docs/linter/#h053)

Reported:

```html+django
<p id="note">One</p>
<p id="note">Two</p>
```

Not reported:

```html+django
<p id="note-1">One</p>
<p id="note-2">Two</p>
```

### H054

Interactive element should not be nested inside another. [Why?](https://djlint.com/docs/linter/#h054)

Reported:

```html+django
<a href="/cart"><button type="button">Cart</button></a>
```

Not reported:

```html+django
<a href="/cart" class="button">Cart</a>
```

### H055

Lang attribute should be a language tag such as en or pt-BR. [Why?](https://djlint.com/docs/linter/#h055)

Reported:

```html+django
<!DOCTYPE html>
<html lang="english">
</html>
```

Not reported:

```html+django
<!DOCTYPE html>
<html lang="en">
</html>
```

### H056

Src should not be empty. [Why?](https://djlint.com/docs/linter/#h056)

Reported:

```html+django
<img src="" alt="A cat">
```

Not reported:

```html+django
<img src="cat.png" alt="A cat">
```

### H057

Video should have a captions track. [Why?](https://djlint.com/docs/linter/#h057)

Reported:

```html+django
<video src="cat.mp4" controls></video>
```

Not reported:

```html+django
<video src="cat.mp4" controls>
    <track kind="captions" src="cat.vtt">
</video>
```

## Template syntax

They run under every profile but `html` and `mako`.

### T001

Variables should be wrapped in a whitespace. [Why?](https://djlint.com/docs/linter/#t001)

Not for `golang`, `handlebars`.

Reported:

```html+django
{{user.name}}
```

Not reported:

```html+django
{{ user.name }}
```

### T002

Double quotes should be used in tags. [Why?](https://djlint.com/docs/linter/#t002)

Reported:

```html+django
{% extends 'base.html' %}
```

Not reported:

```html+django
{% extends "base.html" %}
```

### T003

Endblock should have name. Ex: {% endblock body %}. [Why?](https://djlint.com/docs/linter/#t003)

Off by default: turn it on with `--include T003`.

Reported:

```html+django
{% block body %}
    <p>Hello</p>
{% endblock %}
```

Not reported:

```html+django
{% block body %}
    <p>Hello</p>
{% endblock body %}
```

### T027

Unclosed string found in template syntax. [Why?](https://djlint.com/docs/linter/#t027)

Reported:

```html+django
{% include "menu.html %}
```

Not reported:

```html+django
{% include "menu.html" %}
```

### T028

Consider using spaceless tags inside attribute values. {%- if/for -%} [Why?](https://djlint.com/docs/linter/#t028)

Off by default: turn it on with `--include T028`. Not for `django`.

Reported:

```html+django
<a href="{% if shop %}/shop{% endif %}">Shop</a>
```

Not reported:

```html+django
<a href="{%- if shop -%}/shop{%- endif -%}">Shop</a>
```

### T032

Extra whitespace found in template tags. [Why?](https://djlint.com/docs/linter/#t032)

Reported:

```html+django
{%  if user %}Hello{% endif %}
```

Not reported:

```html+django
{% if user %}Hello{% endif %}
```

### T034

Did you intend to use {% ... %} instead of {% ... }%? [Why?](https://djlint.com/docs/linter/#t034)

Reported:

```html+django
{% if user }%Hello{% endif %}
```

Not reported:

```html+django
{% if user %}Hello{% endif %}
```

### T038

Block tag has no matching end tag. [Why?](https://djlint.com/docs/linter/#t038)

Reported:

```html+django
{% if user %}
    <p>Hello</p>
```

Not reported:

```html+django
{% if user %}
    <p>Hello</p>
{% endif %}
```

### T039

Unclosed template tag found. [Why?](https://djlint.com/docs/linter/#t039)

Reported:

```html+django
{% if user
<p>Hello</p>
```

Not reported:

```html+django
{% if user %}
    <p>Hello</p>
{% endif %}
```

### T040

Missing or empty template name in extends or include tag. [Why?](https://djlint.com/docs/linter/#t040)

Reported:

```html+django
{% extends %}
```

Not reported:

```html+django
{% extends "base.html" %}
```

### T041

Extends tag should be the first tag in the template. [Why?](https://djlint.com/docs/linter/#t041)

Not for `angular`, `golang`, `handlebars`, `liquid`.

Reported:

```html+django
<p>Hello</p>
{% extends "base.html" %}
```

Not reported:

```html+django
{% extends "base.html" %}
{% block body %}<p>Hello</p>{% endblock %}
```

### T042

Content outside a block is not rendered in a template that extends another. [Why?](https://djlint.com/docs/linter/#t042)

Not for `angular`, `golang`, `handlebars`, `liquid`.

Reported:

```html+django
{% extends "base.html" %}
<p>Hello</p>
```

Not reported:

```html+django
{% extends "base.html" %}
{% block body %}<p>Hello</p>{% endblock %}
```

### T043

Block name is used more than once in the template. [Why?](https://djlint.com/docs/linter/#t043)

Not for `angular`, `golang`, `handlebars`, `liquid`.

Reported:

```html+django
{% block body %}One{% endblock %}
{% block body %}Two{% endblock %}
```

Not reported:

```html+django
{% block body %}One{% endblock %}
{% block footer %}Two{% endblock %}
```

### T044

Output tag holds a statement keyword; use a block tag. [Why?](https://djlint.com/docs/linter/#t044)

Not for `angular`, `golang`, `handlebars`.

Reported:

```html+django
{{ if user }}
```

Not reported:

```html+django
{% if user %}Hello{% endif %}
```

### T045

Template tag inside an html comment still runs; use a template comment to disable it. [Why?](https://djlint.com/docs/linter/#t045)

Reported:

```html+django
<!-- {% include "menu.html" %} -->
```

Not reported:

```html+django
{# {% include "menu.html" %} #}
```

## Django

They run under the `django` profile.

### D004

(Django) Static urls should follow {% static path/to/file %} pattern. [Why?](https://djlint.com/docs/linter/#d004)

Reported:

```html+django
<link rel="stylesheet" href="/static/shop.css">
```

Not reported:

```html+django
<link rel="stylesheet" href="{% static 'shop.css' %}">
```

### D018

(Django) Internal links should use the {% url ... %} pattern. [Why?](https://djlint.com/docs/linter/#d018)

Reported:

```html+django
<a href="/cart">Cart</a>
```

Not reported:

```html+django
<a href="{% url 'cart' %}">Cart</a>
```

### D058

(Django) Template tag or comment spans lines, which Django reads as text. [Why?](https://djlint.com/docs/linter/#d058)

Reported:

```html+django
{% include
   "menu.html" %}
```

Not reported:

```html+django
{% include "menu.html" %}
```

### D059

(Django) Consecutive {# #} comment lines should be one {% comment %} block. [Why?](https://djlint.com/docs/linter/#d059)

Off by default: turn it on with `--include D059`.

Reported:

```html+django
{# The menu #}
{# of the shop #}
```

Not reported:

```html+django
{% comment %}
    The menu
    of the shop
{% endcomment %}
```

## Jinja

They run under the `jinja` profile.

### J004

(Jinja) Static urls should follow {{ url_for('static'..) }} pattern. [Why?](https://djlint.com/docs/linter/#j004)

Reported:

```html+django
<link rel="stylesheet" href="/static/shop.css">
```

Not reported:

```html+django
<link rel="stylesheet" href="{{ url_for('static', filename='shop.css') }}">
```

### J018

(Jinja) Internal links should use the {{ url_for() ... }} pattern. [Why?](https://djlint.com/docs/linter/#j018)

Reported:

```html+django
<a href="/cart">Cart</a>
```

Not reported:

```html+django
<a href="{{ url_for('cart') }}">Cart</a>
```
