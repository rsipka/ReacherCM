export interface MaskSelection {
	before: string;
	selected: string;
	after: string;
}

export const MAX_MASK_SELECTION = 1024;

export function canMaskSelection(text: string): boolean {
	return text.length <= MAX_MASK_SELECTION && !!text.trim() && !/[\r\n]/.test(text);
}

export function literalMaskPattern(text: string): string {
	// Encode edge spaces so the settings' line trimming keeps them in the rule.
	return text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&').replace(/^[ \t]+|[ \t]+$/g, (edge) =>
		edge.replace(/ /g, '\\x20').replace(/\t/g, '\\t')
	);
}

const field = /^[ \t]*(?:export[ \t]+)?([A-Za-z_][A-Za-z0-9_.-]{1,63})[ \t]*(=|:[ \t]+)[ \t]*/;

/** Infer rules only when the sample has a recognizable field or ID format. */
export function suggestMaskPattern({ before, selected, after }: MaskSelection): string {
	const context = field.exec(before);
	const own = field.exec(selected);
	// A lone token can itself contain '=', so only generalize it as an
	// assignment when it has a conventional field name or separator spacing.
	const ownField = own && (/^[A-Z]+(?:_[A-Z]+)+$/.test(own[1])
		|| /(?:^|[_.-])(?:password|passwd|passphrase|token|secret|key)$/i.test(own[1])
		|| /[ \t]=|=[ \t]|:[ \t]/.test(own[0])) ? own : null;
	const quote = context && before.slice(context[0].length);
	const wholeValue = quote === '' ? !after.trim() : (quote === '"' || quote === "'") && after.trim() === quote;
	const match = context && wholeValue ? context : ownField;
	if (match && (match === context || selected.length > match[0].length)) {
		const key = literalMaskPattern(match[1]);
		const separator = match[2] === '=' ? '=[ \\t]*' : ':[ \\t]+';
		return `^[ \\t]*(?:export[ \\t]+)?${key}[ \\t]*${separator}.+`;
	}

	const id = /^([A-Z][A-Z0-9]{1,15}[-_])([0-9]{3,16})$/.exec(selected);
	return id ? `\\b${id[1]}[0-9]{${id[2].length}}\\b` : '';
}
