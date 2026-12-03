def publish_args(root, page, config):
    return ["publish", "--worktree", str(root), "--page", str(page), "--config", str(config)]
