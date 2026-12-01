{{- /* The Markdown copy of an example workspace's Cargo.toml: the same file as a `toml` fence. */ -}}
{{- $dir := .Get 0 }}
{{- with resources.Get (printf "examples/%s/Cargo.toml" $dir) }}
  {{- printf "```toml\n%s\n```" (strings.TrimSpace .Content) }}
{{- else }}
  {{- errorf "cargofile: examples/%s/Cargo.toml does not exist: %s" $dir .Position }}
{{- end }}
