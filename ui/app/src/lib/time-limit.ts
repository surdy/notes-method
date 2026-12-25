/** Whether `work` ends in time. If it fails in time, so does this. */
export function endsWithin(work: Promise<unknown>, ms: number): Promise<boolean> {
	return new Promise((resolve, reject) => {
		const timer = setTimeout(() => resolve(false), ms);
		work.then(() => resolve(true), reject).finally(() => clearTimeout(timer));
	});
}
