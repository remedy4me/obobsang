"""Semantic tokens for comparing DOM returned by Go and Rust, independent of map order."""
from html.parser import HTMLParser


class DOM(HTMLParser):
    """Compare decoded data, exact node order and unordered HTML attributes."""
    def __init__(self, value, ignore_updated=False):
        super().__init__()
        self.parts = []
        self.ignore_updated = ignore_updated
        self.feed(value)
        self.close()

    def handle_starttag(self, tag, attrs):
        if self.ignore_updated:
            attrs = [(k,v) for k,v in attrs if k != "updated"]
        self.parts.append((tag, sorted(attrs)))

    def handle_endtag(self, tag):
        self.parts.append("/" + tag)

    def handle_data(self, value):
        self.parts.append(("text", value))

    def handle_comment(self, data):
        self.parts.append(("comment", data))

    def handle_decl(self, decl):
        self.parts.append(("declaration", decl))

    def handle_pi(self, data):
        self.parts.append(("processing instruction", data))
