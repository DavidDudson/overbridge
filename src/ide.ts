/** The editors `ide` names; `none` means no editor link, only the GitHub permalink. */
const IdeName = { VsCode: "vscode", Zed: "zed", WebStorm: "webstorm", None: "none" } as const;

type IdeName = (typeof IdeName)[keyof typeof IdeName];

/** The resolved `ide` key: `ide: zed` or `ide: { name, link?, github? }`. */
export interface IdeConfig {
  name: IdeName;
  /** Editor link template for a file reference: `link`, else the ide's default; unset for `none`. */
  link?: string;
  /** Add a GitHub permalink after the editor link. Default true. */
  github: boolean;
}
