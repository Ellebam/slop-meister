from collections import deque


class Client:
    def __init__(self, *responses):
        self.origin = "https://jira.example.invalid/app"
        self.responses = deque(responses)
        self.calls = []

    def get(self, path, query=None):
        self.calls.append((path, query))
        return self.responses.popleft()

    def url(self, path, query=None):
        suffix = "?pageId=" + str(query["pageId"]) if query else ""
        return self.origin + "/" + path + suffix
